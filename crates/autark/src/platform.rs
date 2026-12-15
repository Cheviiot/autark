//! Thin platform bridges: Android system services through minimal JNI calls,
//! with harmless stubs when compiled on a host for tests.

pub const IS_ANDROID: bool = cfg!(target_os = "android");

pub fn set_clipboard(text: &str) {
    #[cfg(target_os = "android")]
    {
        if let Err(err) = gpui_mobile::packages::clipboard::set_text(text) {
            log::warn!("clipboard set failed: {err}");
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = text;
    }
}

pub fn get_clipboard() -> Option<String> {
    #[cfg(target_os = "android")]
    {
        match gpui_mobile::packages::clipboard::get_text() {
            Ok(text) => text,
            Err(err) => {
                log::warn!("clipboard get failed: {err}");
                None
            }
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        None
    }
}

pub fn haptic(enabled: bool, ms: u64) {
    if !enabled {
        return;
    }
    #[cfg(target_os = "android")]
    {
        let _ = gpui_mobile::packages::vibration::vibrate(ms as u32);
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = ms;
    }
}

pub fn show_system_keyboard() {
    #[cfg(target_os = "android")]
    gpui_mobile::show_keyboard();
}

pub fn hide_system_keyboard() {
    #[cfg(target_os = "android")]
    gpui_mobile::hide_keyboard();
}

/// Open a URL in the system browser through `AutarkActivity.autarkOpenUrl`.
pub fn open_url(url: &str) {
    #[cfg(target_os = "android")]
    {
        use gpui_mobile::android::jni as jni_helpers;
        use jni::objects::JValue;
        let result = jni_helpers::with_env(|env| {
            let activity = jni_helpers::activity(env)?;
            let text = env.new_string(url).map_err(|e| e.to_string())?;
            env.call_method(
                &activity,
                jni::jni_str!("autarkOpenUrl"),
                jni::jni_sig!("(Ljava/lang/String;)V"),
                &[JValue::Object(&text)],
            )
            .map(|_| ())
            .map_err(|e| {
                env.exception_clear();
                e.to_string()
            })
        });
        if let Err(err) = result {
            log::warn!("open_url failed: {err}");
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = url;
    }
}

/// Share text via `AutarkActivity.autarkShareText`.
pub fn share_text(text: &str) {
    #[cfg(target_os = "android")]
    {
        use gpui_mobile::android::jni as jni_helpers;
        use jni::objects::JValue;
        let result = jni_helpers::with_env(|env| {
            let activity = jni_helpers::activity(env)?;
            let jtext = env.new_string(text).map_err(|e| e.to_string())?;
            env.call_method(
                &activity,
                jni::jni_str!("autarkShareText"),
                jni::jni_sig!("(Ljava/lang/String;)V"),
                &[JValue::Object(&jtext)],
            )
            .map(|_| ())
            .map_err(|e| {
                env.exception_clear();
                e.to_string()
            })
        });
        if let Err(err) = result {
            log::warn!("share_text failed: {err}");
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = text;
    }
}

/// Device description for the Settings/About page.
pub fn device_description() -> String {
    #[cfg(target_os = "android")]
    {
        gpui_mobile::android::jni::with_env(|env| {
            let activity = gpui_mobile::android::jni::activity(env)?;
            let sdk = env
                .call_method(
                    &activity,
                    jni::jni_str!("autarkSdkInt"),
                    jni::jni_sig!("()I"),
                    &[],
                )
                .and_then(|v| v.i())
                .unwrap_or(0);
            Ok(format!("Android API {sdk}"))
        })
        .unwrap_or_else(|_| "Android".into())
    }
    #[cfg(not(target_os = "android"))]
    {
        format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
    }
}

#[derive(Clone, Debug)]
pub struct SafEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub doc_uri: String,
}

#[cfg(target_os = "android")]
fn call_static_strings(
    class_name: &str,
    method: &str,
    sig: &str,
    args: &[&str],
) -> Result<String, String> {
    use gpui_mobile::android::jni as jni_helpers;
    let class_name = class_name.to_string();
    let method_owned = method.to_string();
    let values_owned: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let runtime_sig = jni::signature::RuntimeMethodSignature::from_str(sig)
        .map_err(|e| format!("неверная подпись JNI {sig}: {e}"))?;
    jni_helpers::with_env(move |env| {
        let activity = jni_helpers::activity(env)?;
        let cls = jni_helpers::find_app_class(env, &class_name)?;
        let mut jstrings = Vec::new();
        for a in &values_owned {
            let s = env.new_string(a.as_str()).map_err(|e| e.to_string())?;
            jstrings.push(s);
        }
        let mut values: Vec<jni::objects::JValue> = Vec::with_capacity(1 + jstrings.len());
        values.push(jni::objects::JValue::Object(&activity));
        for s in &jstrings {
            values.push(jni::objects::JValue::Object(s));
        }
        let method_name = jni::strings::JNIString::new(method_owned);
        let method_sig = runtime_sig.method_signature();
        let res = env
            .call_static_method(&cls, &method_name, &method_sig, &values)
            .map_err(|e| {
                env.exception_describe();
                env.exception_clear();
                e.to_string()
            })?;
        let obj = res.l().map_err(|e| e.to_string())?;
        Ok(jni_helpers::get_string(env, &obj))
    })
}

pub fn saf_pick_tree() -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        use gpui_mobile::android::jni as jni_helpers;
        use jni::objects::JValue;
        jni_helpers::with_env(|env| {
            let activity = jni_helpers::activity(env)?;
            env.call_method(
                &activity,
                jni::jni_str!("autarkPickTree"),
                jni::jni_sig!("()V"),
                &[JValue::Void; 0],
            )
            .map(|_| ())
            .map_err(|e| {
                env.exception_clear();
                e.to_string()
            })
        })
    }
    #[cfg(not(target_os = "android"))]
    {
        Err("SAF доступен только на Android".into())
    }
}

pub fn saf_take_picked_tree() -> Option<String> {
    #[cfg(target_os = "android")]
    {
        use gpui_mobile::android::jni as jni_helpers;
        use jni::objects::JValue;
        let result = jni_helpers::with_env(|env| {
            let activity = jni_helpers::activity(env)?;
            let value = env
                .call_method(
                    &activity,
                    jni::jni_str!("autarkTakePickedTree"),
                    jni::jni_sig!("()Ljava/lang/String;"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|e| e.to_string())?;
            Ok(jni_helpers::get_string(env, &value))
        });
        result.ok().filter(|s| !s.is_empty())
    }
    #[cfg(not(target_os = "android"))]
    {
        None
    }
}

fn parse_saf_result(result: Result<String, String>) -> Result<String, String> {
    match result {
        Ok(s) if s.starts_with("ERR:") => Err(s[4..].to_string()),
        Ok(s) => Ok(s),
        Err(e) => Err(e),
    }
}

pub fn saf_list(root_uri: &str, doc_uri: &str) -> Result<Vec<SafEntry>, String> {
    #[cfg(target_os = "android")]
    {
        let result = call_static_strings(
            "io.github.cheviiot.autark.AutarkStorage",
            "list",
            "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            &[root_uri, doc_uri],
        );
        let text = parse_saf_result(result)?;
        let value: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("некорректный ответ SAF: {e}"))?;
        let mut out = Vec::new();
        if let Some(arr) = value.as_array() {
            for item in arr {
                let name = item
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if name.is_empty() {
                    continue;
                }
                out.push(SafEntry {
                    name,
                    is_dir: item
                        .get("is_dir")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    size: item.get("size").and_then(|v| v.as_u64()).unwrap_or(0),
                    doc_uri: item
                        .get("uri")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                });
            }
        }
        out.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(out)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (root_uri, doc_uri);
        Err("SAF доступен только на Android".into())
    }
}

pub fn saf_import(doc_uri: &str, dest: &std::path::Path) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        let dest = dest.to_string_lossy().to_string();
        let text = parse_saf_result(call_static_strings(
            "io.github.cheviiot.autark.AutarkStorage",
            "importToLocal",
            "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            &[doc_uri, &dest],
        ))?;
        if text.starts_with("OK:") {
            Ok(())
        } else {
            Err(text)
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (doc_uri, dest);
        Err("SAF доступен только на Android".into())
    }
}

pub fn saf_export(
    parent_doc_uri: &str,
    src: &std::path::Path,
    name: &str,
) -> Result<String, String> {
    #[cfg(target_os = "android")]
    {
        let src = src.to_string_lossy().to_string();
        let text = parse_saf_result(call_static_strings(
            "io.github.cheviiot.autark.AutarkStorage",
            "exportFromLocal",
            "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            &[parent_doc_uri, name, &src, "application/octet-stream"],
        ))?;
        Ok(text.trim_start_matches("OK:").to_string())
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (parent_doc_uri, src, name);
        Err("SAF доступен только на Android".into())
    }
}

pub fn saf_mkdir(parent_doc_uri: &str, name: &str) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        let text = parse_saf_result(call_static_strings(
            "io.github.cheviiot.autark.AutarkStorage",
            "mkdir",
            "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            &[parent_doc_uri, name],
        ))?;
        if text.starts_with("OK:") {
            Ok(())
        } else {
            Err(text)
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (parent_doc_uri, name);
        Err("SAF доступен только на Android".into())
    }
}

pub fn saf_delete(doc_uri: &str) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        let text = parse_saf_result(call_static_strings(
            "io.github.cheviiot.autark.AutarkStorage",
            "delete",
            "(Landroid/app/Activity;Ljava/lang/String;)Ljava/lang/String;",
            &[doc_uri],
        ))?;
        if text.starts_with("OK") {
            Ok(())
        } else {
            Err(text)
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = doc_uri;
        Err("SAF доступен только на Android".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_stubs_are_safe() {
        set_clipboard("x");
        assert!(get_clipboard().is_none());
        haptic(false, 10);
        assert!(!device_description().is_empty());
    }
}
