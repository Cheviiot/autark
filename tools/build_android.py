#!/usr/bin/env python3
"""Build Autark's native libraries and Android APK.

The APK is packaged directly with the Android SDK build-tools (aapt2, d8,
zipalign, apksigner) and javac — no Gradle or AndroidX dependencies are used.

Usage:
    python3 tools/build_android.py [--profile debug|release] [--abis arm64-v8a,x86_64]
                                   [--skip-rust] [--skip-apk]

Toolchain discovery (override with environment variables):
    ANDROID_HOME / ANDROID_SDK_ROOT   Android SDK (default ~/.local/share/toolchains/android-sdk)
    JAVA_HOME                         JDK 21 (default ~/.local/share/toolchains/jdk-21)
    GPUI_MOBILE_DIR                   pinned gpui-mobile checkout (default external/gpui-mobile)
    AUTARK_BUILD_DIR                  intermediate build output (default under agent-work)
"""
from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_SDK = Path.home() / ".local/share/toolchains/android-sdk"
DEFAULT_JDK = Path.home() / ".local/share/toolchains/jdk-21"
DEFAULT_BUILD = Path.home() / ".cache/agent-work/build/autark/android"
DEFAULT_NDK = "29.0.14206865"
MIN_SDK = 36
TARGET_SDK = 36
VERSION_NAME = "0.5.0"
VERSION_CODE = 7
BUILD_TOOLS_PREF = "36.1.0"

ABIS = {
    "arm64-v8a": ("aarch64-linux-android", "aarch64-linux-android", "aarch64_linux_android"),
    "x86_64": ("x86_64-linux-android", "x86_64-linux-android", "x86_64_linux_android"),
}


def log(msg: str) -> None:
    print(f"==> {msg}", flush=True)


def run(cmd: list[str], env: dict[str, str] | None = None, cwd: Path = ROOT) -> None:
    proc = subprocess.run([str(c) for c in cmd], cwd=cwd, env=env)
    if proc.returncode != 0:
        raise SystemExit(f"command failed ({proc.returncode}): {' '.join(map(str, cmd))}")


def capture(cmd: list[str], env: dict[str, str] | None = None, cwd: Path = ROOT) -> str:
    proc = subprocess.run([str(c) for c in cmd], cwd=cwd, env=env, capture_output=True, text=True)
    if proc.returncode != 0:
        raise SystemExit(f"command failed ({proc.returncode}): {' '.join(map(str, cmd))}\n{proc.stderr}")
    return proc.stdout


def find_ndk(sdk: Path) -> Path:
    env_ndk = os.environ.get("ANDROID_NDK_HOME") or os.environ.get("ANDROID_NDK_ROOT")
    if env_ndk and Path(env_ndk).is_dir():
        return Path(env_ndk)
    ndks = sorted((sdk / "ndk").glob("*")) if (sdk / "ndk").is_dir() else []
    if not ndks:
        raise SystemExit(f"no Android NDK found in {sdk}/ndk")
    for ndk in ndks:
        if ndk.name == DEFAULT_NDK:
            return ndk
    return ndks[-1]


def find_build_tools(sdk: Path) -> Path:
    root = sdk / "build-tools"
    if not root.is_dir():
        raise SystemExit(f"Android build-tools not found under {root}")
    preferred = root / BUILD_TOOLS_PREF
    if preferred.is_dir():
        return preferred
    candidates = sorted(p for p in root.iterdir() if p.is_dir())
    if not candidates:
        raise SystemExit(f"no build-tools versions in {root}")
    return candidates[-1]


def android_toolchain() -> tuple[Path, Path, Path, Path, Path]:
    sdk = Path(os.environ.get("ANDROID_HOME") or os.environ.get("ANDROID_SDK_ROOT") or DEFAULT_SDK)
    jdk = Path(os.environ.get("JAVA_HOME") or DEFAULT_JDK)
    if not (sdk / "platforms/android-36/android.jar").is_file():
        raise SystemExit(f"Android SDK platform 36 not found under {sdk}")
    if not (jdk / "bin/java").exists():
        raise SystemExit(f"JDK not found at {jdk}")
    ndk = find_ndk(sdk)
    bt = find_build_tools(sdk)
    host = "linux-x86_64" if sys.platform.startswith("linux") else "darwin-x86_64"
    llvm_bin = ndk / "toolchains/llvm/prebuilt" / host / "bin"
    if not llvm_bin.is_dir():
        raise SystemExit(f"NDK clang toolchain not found at {llvm_bin}")
    return sdk, jdk, ndk, llvm_bin, bt


def api_level(llvm_bin: Path, prefix: str) -> str:
    # NDK r29 exposes native API wrappers up to android35; API 36 (Android 16)
    # shares that native API level.
    for level in (36, 35, 34):
        if (llvm_bin / f"{prefix}{level}-clang").exists():
            return f"{prefix}{level}"
    raise SystemExit(f"no clang wrapper for {prefix} in {llvm_bin}")


def cargo_env_for_abi(llvm_bin: Path, abi: str) -> tuple[str, dict[str, str]]:
    target, prefix, env_suffix = ABIS[abi]
    clang_base = api_level(llvm_bin, prefix)
    clang = llvm_bin / f"{clang_base}-clang"
    clangxx = llvm_bin / f"{clang_base}-clang++"
    ndk = llvm_bin.parent.parent.parent
    env = os.environ.copy()
    env.update({
        f"CC_{env_suffix}": str(clang),
        f"CXX_{env_suffix}": str(clangxx),
        f"AR_{env_suffix}": str(llvm_bin / "llvm-ar"),
        f"RANLIB_{env_suffix}": str(llvm_bin / "llvm-ranlib"),
        f"CFLAGS_{env_suffix}": "-O2 -fPIC",
        f"CXXFLAGS_{env_suffix}": "-O2 -fPIC",
        "ANDROID_NDK_HOME": str(ndk),
        "ANDROID_NDK_ROOT": str(ndk),
        f"CARGO_TARGET_{target.upper().replace('-', '_')}_LINKER": str(clang),
        "RUSTFLAGS": "-C link-arg=-Wl,-z,max-page-size=16384 -C link-arg=-Wl,-z,common-page-size=16384",
    })
    return target, env


def copy_fonts() -> None:
    src = ROOT / "assets/fonts"
    dst = ROOT / "android/app/src/main/assets/fonts"
    dst.mkdir(parents=True, exist_ok=True)
    for ttf in src.glob("*.ttf"):
        target = dst / ttf.name
        if not target.exists() or target.stat().st_size != ttf.stat().st_size:
            shutil.copy2(ttf, target)


def build_rust(abis: list[str], profile: str, llvm_bin: Path) -> None:
    jni_root = ROOT / "android/app/src/main/jniLibs"
    profile_flag = "--release" if profile == "release" else ""
    profile_dir = "release" if profile == "release" else "debug"
    for abi in abis:
        if abi not in ABIS:
            raise SystemExit(f"unsupported ABI {abi}")
        target, env = cargo_env_for_abi(llvm_bin, abi)
        cmd = ["cargo", "build", "-p", "autark", "-p", "autark-exec", "--lib", "--target", target]
        if profile_flag:
            cmd.append(profile_flag)
        log(" ".join(cmd))
        run(cmd, env)
        out_dir = ROOT / "target" / target / profile_dir
        lib_dir = jni_root / abi
        lib_dir.mkdir(parents=True, exist_ok=True)
        shutil.copy2(out_dir / "libautark.so", lib_dir / "libautark.so")
        exec_so = out_dir / "libautark_exec.so"
        if not exec_so.exists():
            exec_so = out_dir / "libautark-exec.so"
        # The exec shim travels inside the bootstrap prefix; keep a copy next
        # to the build products for tools/build_bootstrap.py.
        shim_dir = Path(os.environ.get("AUTARK_BUILD_DIR") or DEFAULT_BUILD) / "shim"
        shim_dir.mkdir(parents=True, exist_ok=True)
        arch = {"arm64-v8a": "aarch64", "x86_64": "x86_64"}.get(abi, abi)
        shutil.copy2(exec_so, shim_dir / f"libautark-exec-{arch}.so")
        shutil.copy2(exec_so, lib_dir / "libautark-exec.so")
        log(f"staged {abi} libautark.so")


def ensure_keystore(build_dir: Path, jdk: Path, profile: str) -> tuple[Path, str, str, str]:
    env_ks = os.environ.get("AUTARK_KEYSTORE")
    if profile == "release" and env_ks and Path(env_ks).exists():
        return (
            Path(env_ks),
            os.environ.get("AUTARK_KEYSTORE_PASSWORD", ""),
            os.environ.get("AUTARK_KEY_ALIAS", "autark"),
            os.environ.get("AUTARK_KEY_PASSWORD", os.environ.get("AUTARK_KEYSTORE_PASSWORD", "")),
        )
    # Debug/local signing identity (never used for published releases).
    local_ks = Path(os.environ.get("AUTARK_LOCAL_KEYSTORE") or (Path.home() / ".cache/agent-work/build/autark/signing/local.keystore"))
    local_ks.parent.mkdir(parents=True, exist_ok=True)
    if not local_ks.exists():
        run([
            jdk / "bin/keytool", "-genkeypair", "-keystore", local_ks,
            "-storepass", "autark-local", "-keypass", "autark-local",
            "-alias", "autark", "-dname", "CN=Autark Local, O=Autark",
            "-keyalg", "RSA", "-keysize", "3072", "-validity", "10000",
        ])
    return local_ks, "autark-local", "autark", "autark-local"


def collect_java_sources(gpui_mobile: Path, gen_dir: Path) -> list[Path]:
    sources = sorted((ROOT / "android/app/src/main/java").rglob("*.java"))
    # Minimal Java adapters from gpui-mobile: the NativeActivity input proxy and
    # clipboard helper (no WebView, no AndroidX, no Material).
    for rel in [
        "src/android/java/dev/gpui/mobile/GpuiInputActivity.java",
        "src/packages/clipboard/java/dev/gpui/mobile/GpuiClipboard.java",
    ]:
        p = gpui_mobile / rel
        if not p.is_file():
            raise SystemExit(f"missing gpui-mobile Java source {p}")
        sources.append(p)
    repo = sorted(gen_dir.rglob("*.java")) if gen_dir.is_dir() else []
    return sources + repo


def build_apk(abis: list[str], profile: str, sdk: Path, jdk: Path, bt: Path) -> Path:
    gpui_dir = Path(os.environ.get("GPUI_MOBILE_DIR") or (ROOT / "external/gpui-mobile")).resolve()
    if not (gpui_dir / "src/android/java").is_dir():
        raise SystemExit(
            f"gpui-mobile checkout missing at {gpui_dir}; "
            "run tools/fetch_deps.py or set GPUI_MOBILE_DIR"
        )
    build_root = Path(os.environ.get("AUTARK_BUILD_DIR") or DEFAULT_BUILD) / f"apk-{profile}"
    if build_root.exists():
        shutil.rmtree(build_root)
    build_root.mkdir(parents=True)
    res_zip = build_root / "res.zip"
    base_apk = build_root / "base.apk"
    aligned_apk = build_root / "aligned.apk"
    android_jar = sdk / "platforms/android-36/android.jar"
    manifest = ROOT / "android/app/src/main/AndroidManifest.xml"
    assets_dir = ROOT / "android/app/src/main/assets"
    res_dir = ROOT / "android/app/src/main/res"
    gen_dir = build_root / "gen"

    # Stage only the bootstrap archives needed by the requested ABIs.
    assets_stage = build_root / "assets"
    shutil.copytree(assets_dir, assets_stage)
    allowed = {f"bootstrap-{ {'arm64-v8a': 'aarch64', 'x86_64': 'x86_64'}.get(abi, abi) }.tar.zst" for abi in abis}
    for archive in assets_stage.glob("bootstrap-*.tar.zst"):
        if archive.name not in allowed:
            archive.unlink()

    log("aapt2 compile resources")
    run([bt / "aapt2", "compile", "--dir", res_dir, "-o", res_zip])
    log("aapt2 link")
    run([
        bt / "aapt2", "link", "-o", base_apk,
        "-I", android_jar,
        "--manifest", manifest,
        "-A", assets_stage,
        "--min-sdk-version", str(MIN_SDK),
        "--target-sdk-version", str(TARGET_SDK),
        "--version-code", str(VERSION_CODE),
        "--version-name", VERSION_NAME,
        "--java", gen_dir,
        res_zip,
    ])
    log("javac")
    classes_dir = build_root / "classes"
    classes_dir.mkdir()
    sources = collect_java_sources(gpui_dir, gen_dir)
    run([
        jdk / "bin/javac", "--release", "11", "-classpath", android_jar,
        "-d", classes_dir, *sources,
    ])
    log("d8")
    dex_dir = build_root / "dex"
    dex_dir.mkdir()
    class_files = sorted(classes_dir.rglob("*.class"))
    run([bt / "d8", "--release", "--min-api", str(MIN_SDK), "--lib", android_jar, "--output", dex_dir, *class_files])

    # Assemble APK: aapt2 output + classes.dex + uncompressed native libraries.
    apk = build_root / "unsigned.apk"
    shutil.copy2(base_apk, apk)
    with_zip = shutil.which("zip")
    if not with_zip:
        raise SystemExit("`zip` command is required to assemble the APK")
    run([with_zip, "-q", "-j", apk, dex_dir / "classes.dex"], cwd=build_root)
    jni_root = ROOT / "android/app/src/main/jniLibs"
    for abi in abis:
        so = jni_root / abi / "libautark.so"
        if not so.exists():
            raise SystemExit(f"missing native library {so}")
        stage = build_root / "lib" / abi
        stage.mkdir(parents=True, exist_ok=True)
        shutil.copy2(so, stage / "libautark.so")
        run([with_zip, "-q", "-0", "-r", "unsigned.apk", f"lib/{abi}/libautark.so"], cwd=build_root)

    log("zipalign (16 KiB pages)")
    run([bt / "zipalign", "-f", "-P", "16", "4", apk, aligned_apk])
    check = subprocess.run([str(bt / "zipalign"), "-c", "-P", "16", "4", str(aligned_apk)])
    if check.returncode != 0:
        raise SystemExit("zipalign verification failed")

    keystore, store_pass, alias, key_pass = ensure_keystore(build_root, jdk, profile)
    dist = ROOT / "dist"
    dist.mkdir(exist_ok=True)
    suffix = "-".join(abis)
    out = dist / f"autark-{profile}-{suffix}.apk"
    log(f"apksigner ({profile})")
    run([
        bt / "apksigner", "sign",
        "--ks", keystore,
        "--ks-pass", f"pass:{store_pass}",
        "--ks-key-alias", alias,
        "--key-pass", f"pass:{key_pass}",
        "--out", out,
        aligned_apk,
    ])
    verify = capture([bt / "apksigner", "verify", "--verbose", "--print-certs", out])
    if "Verified using v2 scheme (APK Signature Scheme v2): true" not in verify and "Verifies" not in verify:
        # apksigner versions differ in wording; rely on exit code 0 from verify above.
        pass
    log(f"APK: {out} ({out.stat().st_size / 1024 / 1024:.1f} MiB)")
    return out


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", choices=["debug", "release"], default="debug")
    parser.add_argument("--abis", default="arm64-v8a")
    parser.add_argument("--skip-rust", action="store_true")
    parser.add_argument("--skip-apk", action="store_true")
    args = parser.parse_args()
    abis = [a.strip() for a in args.abis.split(",") if a.strip()]
    sdk, jdk, ndk, llvm_bin, bt = android_toolchain()
    os.environ["JAVA_HOME"] = str(jdk)
    os.environ["PATH"] = f"{jdk / 'bin'}:{os.environ.get('PATH', '')}"
    copy_fonts()
    if not args.skip_rust:
        build_rust(abis, args.profile, llvm_bin)
    if not args.skip_apk:
        build_apk(abis, args.profile, sdk, jdk, bt)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
