//! `autark` — environment, package manager and SSH CLI.

use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::process::ExitCode;

use autark_core::{AutarkPaths, Config, ThemeRegistry, VERSION};
use autark_pkg::{PkgError, PkgManager, Progress, human_bytes};
use autark_ssh::{SshConfig, SshError, SshPaths};

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().collect();
    let invoked_as_pkg = args
        .first()
        .and_then(|a| Path::new(a).file_name())
        .and_then(|n| n.to_str())
        .map(|n| n == "pkg" || n == "autark-pkg")
        .unwrap_or(false);
    if invoked_as_pkg && args.len() > 1 && args[1] != "pkg" {
        args.insert(1, "pkg".into());
    }
    let code = match run(&args) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("autark: {err}");
            1
        }
    };
    ExitCode::from(code.clamp(0, 255) as u8)
}

fn usage() -> String {
    format!(
        "autark {VERSION} — красивая. нативная. независимая.\n\
\n\
ИСПОЛЬЗОВАНИЕ\n\
  autark <команда> [аргументы]\n\
\n\
ПАКЕТЫ\n\
  autark pkg refresh                 загрузить и проверить подписанный индекс\n\
  autark pkg search <запрос>         поиск по каталогу\n\
  autark pkg install <имя>...        установить пакеты (имя, имя@версия, имя>=1.0)\n\
  autark pkg upgrade [имя...]        обновить установленные пакеты\n\
  autark pkg remove <имя>...         удалить пакеты (--force игнорирует зависимости)\n\
  autark pkg list [--installed]      список каталога или установленных пакетов\n\
  autark pkg show <имя>              сведения о пакете\n\
  autark pkg files <имя>             файлы установленного пакета\n\
  autark pkg repair                  откатить прерванную транзакцию\n\
  autark pkg repos                   показать настройки репозитория\n\
\n\
  `pkg` — краткая команда для `autark pkg` (pkg update = refresh).\n\
\n\
SSH и SFTP\n\
  autark ssh connect <профиль> [--command КОМАНДА]\n\
  autark ssh tunnel <туннель>\n\
  autark ssh keys list|generate <имя>|delete <имя>|import <файл> <имя>|show <имя>\n\
  autark ssh profiles\n\
  autark sftp ls <профиль> [путь] | get <профиль> <удалённый> [локальный] | put <профиль> <локальный> <удалённый>\n\
\n\
ОКРУЖЕНИЕ\n\
  autark status                       сведения об окружении\n\
  autark doctor                       проверка состояния среды\n\
  autark theme list | set <тема>     управление темами оформления\n\
  autark mcp                          нативный MCP-сервер (stdio) для OpenCode\n"
    )
}

fn run(args: &[String]) -> Result<i32, String> {
    let cmd = args.get(1).map(String::as_str).unwrap_or("");
    let rest = if args.len() > 2 { &args[2..] } else { &[] };
    match cmd {
        "" | "-h" | "--help" | "help" => {
            print!("{}", usage());
            Ok(0)
        }
        "--version" | "-V" | "version" => {
            println!("autark {VERSION}");
            Ok(0)
        }
        "pkg" => run_pkg(args.get(2).map(String::as_str).unwrap_or(""), if args.len() > 3 { &args[3..] } else { &[] }),
        "install" | "add" | "search" | "remove" | "uninstall" | "upgrade" | "update" | "refresh" => {
            let mut pkg_args = vec!["pkg".to_string(), cmd.to_string()];
            pkg_args.extend_from_slice(rest);
            run_pkg(cmd, rest)
        }
        "list" => run_pkg("list", rest),
        "status" => cmd_status(),
        "doctor" => cmd_doctor(),
        "theme" | "themes" => cmd_theme(rest),
        "mcp" => {
            let paths = AutarkPaths::from_env();
            autark_mcp::run_stdio(paths).map_err(|e| format!("ошибка MCP-сервера: {e}"))?;
            Ok(0)
        }
        "ssh" => cmd_ssh(args.get(2).map(String::as_str).unwrap_or(""), if args.len() > 3 { &args[3..] } else { &[] }),
        "sftp" => cmd_sftp(args.get(2).map(String::as_str).unwrap_or(""), if args.len() > 3 { &args[3..] } else { &[] }),
        other => Err(format!("неизвестная команда {other:?}; выполните `autark help`")),
    }
}

// ── Package manager CLI ──────────────────────────────────────────────────────

fn arch_name() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "aarch64",
        "x86_64" => "x86_64",
        other => other,
    }
}

fn manager_from_env(args: &[String]) -> PkgManager {
    let paths = AutarkPaths::from_env();
    let mut mgr = PkgManager::new(paths, arch_name());
    if args.iter().any(|a| a == "--offline") {
        mgr.offline = true;
    }
    if let Some(pos) = args.iter().position(|a| a == "--index-url") {
        if let Some(url) = args.get(pos + 1) {
            mgr.index_url = url.clone();
        }
    }
    mgr
}

fn filter_flags(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut skip_next = false;
    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if arg == "--index-url" {
            skip_next = true;
            continue;
        }
        if arg == "--offline" || arg == "--force" || arg == "--yes" || arg == "-y" {
            continue;
        }
        out.push(arg.clone());
    }
    out
}

fn print_progress(interactive: bool) -> impl FnMut(Progress) {
    let mut last_line = String::new();
    move |p: Progress| match p {
        Progress::Message(msg) => {
            if interactive {
                println!("{msg}");
            } else {
                eprintln!("{msg}");
            }
        }
        Progress::Downloading { package, done, total } => {
            if interactive {
                let line = format!(
                    "  {package}: {} / {}",
                    human_bytes(done),
                    human_bytes(total.max(done))
                );
                if line != last_line {
                    eprint!("\r\x1b[K{line}");
                    let _ = io::stderr().flush();
                    last_line = line;
                }
            }
        }
        Progress::IndexFetched { packages } => {
            if !interactive {
                eprintln!("индекс: пакетов {packages}");
            }
        }
        Progress::Resolving => {}
        Progress::Verifying { package } => {
            if !interactive {
                eprintln!("проверка {package}…");
            }
        }
        Progress::Extracting { .. } | Progress::Applying { .. } => {}
        Progress::Done(msg) => {
            if interactive && !last_line.is_empty() {
                eprintln!();
            }
            println!("{msg}");
        }
    }
}

fn run_pkg(sub: &str, args: &[String]) -> Result<i32, String> {
    let mgr = manager_from_env(args);
    let clean = filter_flags(args);
    let interactive = io::stdout().is_terminal();
    let mut progress = print_progress(interactive);
    let map_err = |e: PkgError| format!("{e}");
    match sub {
        "" | "-h" | "--help" | "help" => {
            print!("{}", usage());
            Ok(0)
        }
        "refresh" | "update" => {
            if sub == "update" {
                println!("Обновление индекса пакетов…");
            }
            let index = mgr.refresh_index().map_err(map_err)?;
            println!(
                "доступно пакетов: {} ({} {})",
                index.packages.len(),
                index.repository,
                index.channel
            );
            Ok(0)
        }
        "search" => {
            let query = clean.join(" ");
            let index = mgr.load_index(true).map_err(map_err)?;
            let hits = mgr.search(&index, &query);
            if hits.is_empty() {
                println!("по запросу {query:?} ничего не найдено");
                return Ok(1);
            }
            let width = hits.iter().map(|p| p.name.len()).max().unwrap_or(4).max(4);
            for p in hits {
                println!("{:width$}  {}  {}", p.name, p.version, p.description, width = width);
            }
            Ok(0)
        }
        "show" | "info" => {
            let Some(name) = clean.first() else { return Err("использование: autark pkg show <имя>".into()) };
            let index = mgr.load_index(true).map_err(map_err)?;
            let Some(pkg) = index.find(name, &mgr.arch) else {
                return Err(format!("пакет {name:?} не найден в индексе"));
            };
            let installed = mgr.installed().map_err(map_err)?;
            println!("{} {}", pkg.name, pkg.display_version());
            println!("  {}", pkg.description);
            println!("  лицензия: {}", pkg.license);
            if let Some(home) = &pkg.homepage {
                println!("  сайт:     {home}");
            }
            println!("  арх:      {}", pkg.arch);
            println!("  размер:   {} загрузка, {} установлено", human_bytes(pkg.download_size), human_bytes(pkg.size));
            if !pkg.deps.is_empty() {
                println!("  зависит:  {}", pkg.deps.iter().map(|d| d.to_string()).collect::<Vec<_>>().join(", "));
            }
            println!("  статус:   {}", match installed.get(name) {
                Some(p) if p.version == pkg.version && p.revision == pkg.revision => "установлен".to_string(),
                Some(p) => format!("установлен {} (доступно обновление)", p.display_version()),
                None => "не установлен".to_string(),
            });
            Ok(0)
        }
        "install" | "add" => {
            if clean.is_empty() {
                return Err("использование: autark pkg install <пакет>...".into());
            }
            let index = mgr.load_index(true).map_err(map_err)?;
            progress(Progress::IndexFetched { packages: index.packages.len() });
            progress(Progress::Resolving);
            let plan = mgr.plan_install(&index, &clean, false, false).map_err(map_err)?;
            if plan.actions.is_empty() {
                println!("всё уже установлено и актуально");
                return Ok(0);
            }
            for action in &plan.actions {
                println!(
                    "  {} {} ({})",
                    match action.kind {
                        autark_pkg::ActionKind::Install => "установка",
                        autark_pkg::ActionKind::Upgrade => "обновление",
                    },
                    action.package.full_name(),
                    human_bytes(action.package.download_size)
                );
            }
            mgr.execute_install(&plan, &mut progress).map_err(map_err)?;
            Ok(0)
        }
        "upgrade" | "full-upgrade" => {
            let index = mgr.load_index(true).map_err(map_err)?;
            progress(Progress::IndexFetched { packages: index.packages.len() });
            if clean.is_empty() {
                let upgradable = mgr.upgradable(&index).map_err(map_err)?;
                if upgradable.is_empty() {
                    println!("все пакеты актуальны");
                    return Ok(0);
                }
                for (old, new) in &upgradable {
                    println!("  {} {} → {}", old.name, old.display_version(), new.display_version());
                }
                progress(Progress::Resolving);
                let plan = mgr.plan_install(&index, &[], true, false).map_err(map_err)?;
                mgr.execute_install(&plan, &mut progress).map_err(map_err)?;
            } else {
                progress(Progress::Resolving);
                let plan = mgr.plan_install(&index, &clean, false, true).map_err(map_err)?;
                if plan.actions.is_empty() {
                    println!("все пакеты актуальны");
                    return Ok(0);
                }
                mgr.execute_install(&plan, &mut progress).map_err(map_err)?;
            }
            Ok(0)
        }
        "remove" | "uninstall" | "del" => {
            if clean.is_empty() {
                return Err("использование: autark pkg remove <пакет>...".into());
            }
            let force = args.iter().any(|a| a == "--force");
            let removed = mgr.remove(&clean, force, &mut progress).map_err(map_err)?;
            println!("удалено {}", removed.join(", "));
            Ok(0)
        }
        "list" | "list-installed" => {
            let installed = mgr.installed().map_err(map_err)?;
            let show_installed = sub == "list-installed" || args.iter().any(|a| a == "--installed");
            if show_installed {
                if installed.packages.is_empty() {
                    println!("установленных пакетов нет");
                }
                for pkg in installed.packages.values() {
                    println!("{:16} {}  {}", pkg.name, pkg.display_version(), pkg.description);
                }
            } else if args.iter().any(|a| a == "--upgradable") {
                let index = mgr.load_index(true).map_err(map_err)?;
                for (old, new) in mgr.upgradable(&index).map_err(map_err)? {
                    println!("{:16} {} → {}", old.name, old.display_version(), new.display_version());
                }
            } else {
                let index = mgr.load_index(true).map_err(map_err)?;
                let mut latest: std::collections::BTreeMap<&str, &autark_pkg::PackageMeta> = Default::default();
                for p in index.for_arch(&mgr.arch) {
                    let replace = match latest.get(p.name.as_str()) {
                        Some(cur) => {
                            autark_pkg::VersionKey::parse(&p.version) > autark_pkg::VersionKey::parse(&cur.version)
                                || (autark_pkg::VersionKey::parse(&p.version) == autark_pkg::VersionKey::parse(&cur.version)
                                    && p.revision > cur.revision)
                        }
                        None => true,
                    };
                    if replace {
                        latest.insert(p.name.as_str(), p);
                    }
                }
                for (name, pkg) in latest {
                    let mark = if let Some(inst) = installed.get(name) {
                        if inst.version == pkg.version && inst.revision == pkg.revision { "установлен" } else { "обновить" }
                    } else {
                        ""
                    };
                    println!("{:16} {:12} {:10} {}", name, pkg.version, mark, pkg.description);
                }
            }
            Ok(0)
        }
        "files" => {
            let Some(name) = clean.first() else { return Err("использование: autark pkg files <имя>".into()) };
            let installed = mgr.installed().map_err(map_err)?;
            let Some(pkg) = installed.get(name) else {
                return Err(format!("пакет {name:?} не установлен"));
            };
            for f in &pkg.files {
                println!("{}/{}", mgr.paths.prefix.display(), f);
            }
            Ok(0)
        }
        "repos" => {
            println!("autark  {}  (доверенный ключ: {})", mgr.index_url, autark_pkg::BUILTIN_KEY_ID);
            Ok(0)
        }
        "repair" => {
            let recovered = mgr.recover().map_err(map_err)?;
            if recovered {
                println!("прерванная транзакция откатена");
            } else {
                println!("прерванных транзакций нет");
            }
            Ok(0)
        }
        "clean" => {
            let cache = mgr.paths.packages_cache();
            let mut freed = 0u64;
            if let Ok(entries) = std::fs::read_dir(&cache) {
                for e in entries.filter_map(Result::ok) {
                    let p = e.path();
                    if p.extension().and_then(|x| x.to_str()) == Some("zst") || p.extension().and_then(|x| x.to_str()) == Some("part") {
                        freed += std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                        let _ = std::fs::remove_file(&p);
                    }
                }
            }
            println!("освобождено {}", human_bytes(freed));
            Ok(0)
        }
        other => Err(format!("неизвестная команда pkg {other:?}; выполните `autark pkg help`")),
    }
}

// ── Status / doctor / theme ──────────────────────────────────────────────────

fn cmd_status() -> Result<i32, String> {
    let paths = AutarkPaths::from_env();
    let cfg = Config::load(&paths).map_err(|e| e.to_string())?;
    let (registry, _) = ThemeRegistry::load(&paths.themes_dir());
    let theme = registry.resolve(&cfg.general.theme);
    let installed = autark_pkg::InstalledDb::load(&paths.installed_db()).map_err(|e| e.to_string())?;
    println!("Autark {VERSION}");
    println!("  арх:      {}", arch_name());
    println!("  префикс:  {}", paths.prefix.display());
    println!("  дом:      {}", paths.home.display());
    println!("  оболочка: {}", paths.bin_dir().join(&cfg.general.shell).display());
    println!("  тема:     {} ({})", theme.name, theme.slug);
    println!("  пакеты:   установлено {}", installed.packages.len());
    Ok(0)
}

fn cmd_doctor() -> Result<i32, String> {
    let paths = AutarkPaths::from_env();
    let mut ok = true;
    let mut check = |name: &str, passed: bool, detail: String| {
        println!("{} {name}: {detail}", if passed { "[ok]  " } else { "[fail]" });
        if !passed {
            ok = false;
        }
    };
    check("префикс", paths.prefix.is_dir(), paths.prefix.display().to_string());
    check("дом", paths.home.is_dir(), paths.home.display().to_string());
    let shim = paths.lib_dir().join("libautark-exec.so");
    check("шим exec", shim.is_file(), shim.display().to_string());
    let cfg = Config::load(&paths);
    match &cfg {
        Ok(c) => check("конфигурация", true, format!("тема={} оболочка={}", c.general.theme, c.general.shell)),
        Err(e) => check("конфигурация", false, e.to_string()),
    }
    let cfg = cfg.unwrap_or_default();
    let shell = paths.bin_dir().join(&cfg.general.shell);
    check("оболочка", shell.is_file(), shell.display().to_string());
    let cli = paths.bin_dir().join("autark");
    check("autark CLI", cli.is_file(), cli.display().to_string());
    let (reg, errors) = ThemeRegistry::load(&paths.themes_dir());
    check("темы", errors.is_empty(), format!("доступно {}; ошибок пользователя {}", reg.len(), errors.len()));
    let db = autark_pkg::InstalledDb::load(&paths.installed_db());
    check("база пакетов", db.is_ok(), match db { Ok(d) => format!("установлено {}", d.packages.len()), Err(e) => e.to_string() });
    let active = autark_pkg::txn::active_transaction(&paths).is_some();
    check("транзакции", !active, if active { "есть прерванная транзакция — выполните `autark pkg repair`".into() } else { "чисто".into() });
    let writable = paths.home.join(".autark-write-test");
    let w = std::fs::write(&writable, b"ok").is_ok();
    let _ = std::fs::remove_file(&writable);
    check("запись в дом", w, paths.home.display().to_string());
    Ok(if ok { 0 } else { 1 })
}

fn cmd_theme(args: &[String]) -> Result<i32, String> {
    let paths = AutarkPaths::from_env();
    let (registry, _) = ThemeRegistry::load(&paths.themes_dir());
    match args.first().map(String::as_str) {
        None | Some("list") => {
            let cfg = Config::load(&paths).map_err(|e| e.to_string())?;
            for theme in registry.list() {
                let mark = if theme.slug == cfg.general.theme { "*" } else { " " };
                println!("{mark} {:20} {} ({})", theme.slug, theme.name, if theme.is_dark() { "тёмная" } else { "светлая" });
            }
            Ok(0)
        }
        Some("set") => {
            let Some(slug) = args.get(1) else { return Err("использование: autark theme set <тема>".into()) };
            let Some(theme) = registry.get(slug) else {
                return Err(format!("неизвестная тема {slug:?}; выполните `autark theme list`"));
            };
            let mut cfg = Config::load(&paths).map_err(|e| e.to_string())?;
            cfg.general.theme = theme.slug.clone();
            cfg.save(&paths).map_err(|e| e.to_string())?;
            let applied = theme.apply_to_environment(&paths).map_err(|e| e.to_string())?;
            println!(
                "тема установлена: {} ({}); записано файлов: {}. Новые оболочки подхватят её автоматически; в текущей выполните `source ~/.config/autark/theme.env`.",
                theme.name,
                theme.slug,
                applied.files.len()
            );
            Ok(0)
        }
        Some("show") => {
            let slug = args.get(1).map(String::as_str).unwrap_or(autark_core::DEFAULT_THEME);
            let theme = registry.resolve(slug);
            print!("{}", theme.to_toml());
            Ok(0)
        }
        Some(other) => Err(format!("неизвестная команда theme {other:?}")),
    }
}

// ── SSH / SFTP CLI ───────────────────────────────────────────────────────────

fn cmd_ssh(sub: &str, args: &[String]) -> Result<i32, String> {
    let paths = AutarkPaths::from_env();
    let sp = SshPaths::from_paths(&paths);
    let cfg = SshConfig::load(&sp);
    let map = |e: SshError| format!("{e}");
    match sub {
        "" | "help" | "-h" | "--help" => {
            println!("использование: autark ssh connect <профиль> [--command КОМАНДА]");
            println!("       autark ssh tunnel <туннель>");
            println!("       autark ssh keys list|generate <имя>|delete <имя>|import <файл> <имя>|show <имя>");
            println!("       autark ssh profiles | known-hosts | forget-host <узел>");
            Ok(0)
        }
        "profiles" | "list" => {
            if cfg.profiles.is_empty() {
                println!("SSH-профили не настроены (~/.config/autark/ssh.toml)");
            }
            for p in &cfg.profiles {
                println!("{}  {}  {}  ключ={}", p.id, p.target(), match p.auth { autark_ssh::AuthMethod::Key => "ключ", autark_ssh::AuthMethod::Password => "пароль" }, p.key);
            }
            Ok(0)
        }
        "keys" => {
            let action = args.first().map(String::as_str).unwrap_or("list");
            match action {
                "list" => {
                    for k in autark_ssh::list_keys(&sp) {
                        println!("{}  {}", k.name, k.fingerprint);
                    }
                    Ok(0)
                }
                "generate" | "gen" => {
                    let name = args.get(1).ok_or("использование: autark ssh keys generate <имя>")?;
                    let info = autark_ssh::generate_key(&sp, name).map_err(map)?;
                    println!("{}", info.public_key);
                    Ok(0)
                }
                "delete" | "rm" => {
                    let name = args.get(1).ok_or("использование: autark ssh keys delete <имя>")?;
                    autark_ssh::delete_key(&sp, name).map_err(map)?;
                    println!("ключ {name} удалён");
                    Ok(0)
                }
                "import" => {
                    let file = args.get(1).ok_or("использование: autark ssh keys import <файл> <имя>")?;
                    let name = args.get(2).ok_or("использование: autark ssh keys import <файл> <имя>")?;
                    let info = autark_ssh::import_key(&sp, name, Path::new(file)).map_err(map)?;
                    println!("{}", info.public_key);
                    Ok(0)
                }
                "show" => {
                    let name = args.get(1).ok_or("использование: autark ssh keys show <имя>")?;
                    let keys = autark_ssh::list_keys(&sp);
                    let Some(k) = keys.iter().find(|k| k.name == *name) else {
                        return Err(format!("ключ {name:?} не найден"));
                    };
                    println!("{}", k.public_key);
                    Ok(0)
                }
                other => Err(format!("неизвестная команда ssh keys {other:?}")),
            }
        }
        "known-hosts" => {
            if let Ok(text) = std::fs::read_to_string(&sp.known_hosts) {
                print!("{text}");
            }
            Ok(0)
        }
        "forget-host" => {
            let host = args.get(1).ok_or("использование: autark ssh forget-host <узел>")?;
            if sp.known_hosts.exists() {
                let text = std::fs::read_to_string(&sp.known_hosts).map_err(|e| e.to_string())?;
                let kept: Vec<&str> = text
                    .lines()
                    .filter(|l| !l.starts_with(&format!("{host} ")) && !l.starts_with(&format!("[{host}]:")))
                    .collect();
                let out = format!("{}\n", kept.join("\n"));
                autark_core::config::write_atomic(&sp.known_hosts, out.as_bytes()).map_err(|e| e.to_string())?;
            }
            Ok(0)
        }
        "connect" => {
            let Some(query) = args.first() else { return Err("использование: autark ssh connect <профиль> [--command КОМАНДА]".into()) };
            let profile = autark_ssh::resolve_profile(&cfg, query).map_err(map)?.clone();
            let command = args.iter().position(|a| a == "--command").and_then(|i| args.get(i + 1)).cloned();
            let password = if profile.auth == autark_ssh::AuthMethod::Password {
                Some(autark_ssh::prompt_password(&format!("Пароль {}@{}: ", profile.user, profile.host)).map_err(map)?)
            } else {
                None
            };
            if let Some(cmd) = command {
                let conn = autark_ssh::block_on(autark_ssh::connect_profile(&sp, &profile, password.as_deref())).map_err(map)?;
                let out = autark_ssh::block_on(conn.exec(&cmd)).map_err(map)?;
                let _ = io::stdout().write_all(&out.stdout);
                let _ = io::stderr().write_all(&out.stderr);
                autark_ssh::block_on(conn.disconnect());
                Ok(out.exit_code.unwrap_or(0) as i32)
            } else {
                autark_ssh::block_on(autark_ssh::interactive_shell(&sp, &profile, password.as_deref())).map_err(map)
            }
        }
        "tunnel" => {
            let Some(query) = args.first() else { return Err("использование: autark ssh tunnel <туннель>".into()) };
            let tunnel = cfg.tunnel(query).ok_or_else(|| format!("туннель {query:?} не найден"))?.clone();
            let profile = autark_ssh::resolve_profile(&cfg, &tunnel.profile_id).map_err(map)?.clone();
            let password = if profile.auth == autark_ssh::AuthMethod::Password {
                Some(autark_ssh::prompt_password(&format!("Пароль {}@{}: ", profile.user, profile.host)).map_err(map)?)
            } else {
                None
            };
            let (tx, rx) = tokio::sync::watch::channel(false);
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())?;
            runtime.block_on(async move {
                let stop_task = tokio::spawn(async move {
                    let _ = tokio::signal::ctrl_c().await;
                    let _ = tx.send(true);
                });
                let result = autark_ssh::run_tunnel(&sp, &profile, &tunnel, password.as_deref(), rx, |line| {
                    println!("{line}");
                    let _ = io::stdout().flush();
                })
                .await;
                stop_task.abort();
                result.map_err(map)
            })?;
            Ok(0)
        }
        other => Err(format!("неизвестная команда ssh {other:?}")),
    }
}

fn cmd_sftp(sub: &str, args: &[String]) -> Result<i32, String> {
    let paths = AutarkPaths::from_env();
    let sp = SshPaths::from_paths(&paths);
    let cfg = SshConfig::load(&sp);
    let map = |e: SshError| format!("{e}");
    let profile_name = args.first().map(String::as_str).ok_or("использование: autark sftp <ls|get|put> <профиль> ...")?;
    let profile = autark_ssh::resolve_profile(&cfg, profile_name).map_err(map)?.clone();
    let password = if profile.auth == autark_ssh::AuthMethod::Password {
        Some(autark_ssh::prompt_password(&format!("Пароль {}@{}: ", profile.user, profile.host)).map_err(map)?)
    } else {
        None
    };
    let rest = if args.len() > 1 { &args[1..] } else { &[] };
    autark_ssh::block_on(async {
        let conn = autark_ssh::connect_sftp(&sp, &profile, password.as_deref()).await.map_err(map)?;
        match sub {
            "ls" => {
                let path = match rest.first() {
                    Some(p) => p.clone(),
                    None => conn.home().await.map_err(map)?,
                };
                println!("{path}:");
                for e in conn.list(&path).await.map_err(map)? {
                    println!(
                        "{} {:>10} {}",
                        if e.is_dir { "d" } else { "-" },
                        if e.is_dir { String::new() } else { human_bytes(e.size) },
                        e.name
                    );
                }
                Ok(0)
            }
            "get" => {
                let remote = rest.first().ok_or("использование: autark sftp get <профиль> <удалённый> [локальный]")?;
                let local = rest
                    .get(1)
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(|| {
                        Path::new(remote)
                            .file_name()
                            .map(std::path::PathBuf::from)
                            .unwrap_or_else(|| std::path::PathBuf::from("download"))
                    });
                let n = conn.download(remote, &local).await.map_err(map)?;
                println!("{} → {} ({})", remote, local.display(), human_bytes(n));
                Ok(0)
            }
            "put" => {
                let local = rest.first().ok_or("использование: autark sftp put <профиль> <локальный> <удалённый>")?;
                let remote = rest.get(1).ok_or("использование: autark sftp put <профиль> <локальный> <удалённый>")?;
                let n = conn.upload(Path::new(local), remote).await.map_err(map)?;
                println!("{} → {} ({})", local, remote, human_bytes(n));
                Ok(0)
            }
            other => Err(format!("неизвестная команда sftp {other:?}")),
        }
    })
}
