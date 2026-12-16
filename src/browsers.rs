//! Which browser the seat starts: the person's default browser, asked from the system, never a fixed name.
//! The seat drives the page over the Chromium DevTools port, so only that family can be used. When the default is
//! another browser the seat does not open a different one on its own: the page says so and the person picks.

use std::{ffi::OsStr, path::PathBuf, time::Duration};

#[derive(Clone, Debug, PartialEq)]
pub struct Browser {
    pub name: String,
    /// the program and the arguments that must come before the seat's own
    pub argv: Vec<String>,
}

/// pieces of a name or path that mark a browser of the Chromium family
const FAMILY: [&str; 7] = ["chrom", "brave", "edge", "vivaldi", "opera", "thorium", "yandex"];
#[cfg(unix)]
const BINS: [&str; 10] = ["brave-browser", "brave", "google-chrome-stable", "google-chrome", "chromium", "chromium-browser", "microsoft-edge-stable", "microsoft-edge", "vivaldi-stable", "vivaldi"];

pub fn drivable(s: &str) -> bool {
    let s = s.to_lowercase();
    FAMILY.iter().any(|f| s.contains(f))
}

/// An Exec line as a list: quotes group, the desktop file's field codes (%U, %u, @@u) are dropped.
#[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
fn split_exec(line: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => (quoted, any) = (!quoted, true),
            '\\' if quoted && chars.peek().is_some_and(|n| "\"`$\\".contains(*n)) => cur.push(chars.next().unwrap()),
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => (cur.push(c), any = true).1,
        }
    }
    if any {
        out.push(cur);
    }
    out.retain(|a| !(a.starts_with('%') || a.starts_with("@@")));
    out
}

/// the name and the start command from a desktop file found in `dirs`
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn from_desktop(id: &str, dirs: &[PathBuf]) -> Option<Browser> {
    let text = dirs.iter().find_map(|d| std::fs::read_to_string(d.join(id)).ok())?;
    let key = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)).map(|v| v.trim().to_string());
    let argv = split_exec(&key("Exec=")?);
    (!argv.is_empty()).then(|| Browser { name: key("Name=").unwrap_or_else(|| id.trim_end_matches(".desktop").into()), argv })
}

#[cfg(target_os = "linux")]
fn app_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"));
    let sys = std::env::var("XDG_DATA_DIRS").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut d = vec![data];
    d.extend(sys.split(':').map(PathBuf::from));
    d.extend(["/var/lib/flatpak/exports/share".into(), home.join(".local/share/flatpak/exports/share"), "/var/lib/snapd/desktop".into()]);
    d.into_iter().map(|p| p.join("applications")).collect()
}

/// the default browser as the system reports it
#[allow(unreachable_code, reason = "the block for this platform returns, so the fallback after it runs only on the others")]
fn system_default() -> Option<Browser> {
    #[cfg(target_os = "linux")]
    {
        let x = crate::setup::on_path("xdg-settings", &std::env::var_os("PATH")?)?;
        let (out, _) = crate::setup::run_capture(&x, &["get", "default-web-browser"], Duration::from_secs(3))?;
        return from_desktop(out.trim(), &app_dirs());
    }
    #[cfg(target_os = "macos")]
    {
        let d = crate::setup::on_path("defaults", OsStr::new("/usr/bin"))?;
        let (out, _) = crate::setup::run_capture(&d, &["read", "com.apple.LaunchServices/com.apple.launchservices.secure", "LSHandlers"], Duration::from_secs(3))?;
        // no entry means the system's own browser; -W waits for the new copy to quit, so a headless picture is written before `open` returns
        let id = mac_bundle(&out).unwrap_or_else(|| "com.apple.safari".into());
        return Some(Browser { name: id.clone(), argv: ["open", "-W", "-n", "-b", &id, "--args"].map(String::from).into() });
    }
    #[cfg(windows)]
    {
        let reg = |key: &str, val: &[&str]| {
            let (out, _) = crate::setup::run_capture(std::path::Path::new("reg"), &[&["query", key][..], val].concat(), Duration::from_secs(3))?;
            out.lines().find_map(|l| l.split_once("REG_SZ").map(|(_, v)| v.trim().to_string()))
        };
        let id = reg(r"HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice", &["/v", "ProgId"])?;
        let cmd = reg(&format!(r"HKCR\{id}\shell\open\command"), &["/ve"])?;
        // the registered command carries its own arguments (a single argument switch); only the program is wanted
        let prog = split_exec(&cmd).into_iter().next()?;
        return Some(Browser { name: format!("{id} {prog}"), argv: vec![prog] });
    }
    None
}

/// the bundle id of the https handler in the output of `defaults read ... LSHandlers`
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "only macOS reads LSHandlers"))]
fn mac_bundle(text: &str) -> Option<String> {
    // an entry starts at a line that is only "{"; keys of one entry sit between two such lines
    text.split("\n").collect::<Vec<_>>().split(|l| l.trim() == "{").find_map(|entry| {
        entry
            .iter()
            .any(|l| l.contains("LSHandlerURLScheme") && l.contains("https;"))
            // the last one: a nested version block lists its own RoleAll first
            .then(|| entry.iter().filter_map(|l| l.trim().strip_prefix("LSHandlerRoleAll = ").map(|v| v.trim_end_matches(';').trim_matches('"').to_lowercase())).next_back())?
    })
}

/// browsers of the family that are installed with a command on the path
// shortcut: only unix looks on the path; macOS and Windows offer the default alone, add their install folders when a person asks to choose there
#[allow(unreachable_code, reason = "the block for this platform returns, so the fallback after it runs only on the others")]
fn usable(path: &OsStr) -> Vec<Browser> {
    #[cfg(unix)]
    {
        let mut seen = Vec::new();
        return BINS
            .iter()
            .filter_map(|b| crate::setup::on_path(b, path).map(|p| (b, p)))
            .filter(|(_, p)| {
                let real = p.canonicalize().unwrap_or(p.clone());
                !seen.contains(&real) && {
                    seen.push(real);
                    true
                }
            })
            .map(|(b, p)| Browser { name: b.to_string(), argv: vec![p.display().to_string()] })
            .collect();
    }
    let _ = path;
    Vec::new()
}

fn names(l: &[Browser]) -> String {
    l.iter().map(|b| b.name.as_str()).collect::<Vec<_>>().join(", ")
}

/// The browser the seat starts, or the plain reason it cannot and which ones the person may pick.
/// `chosen` is a pick the person made earlier; it counts only while the default cannot be driven.
pub fn decide(default: Option<Browser>, usable: &[Browser], chosen: Option<&str>) -> Result<Browser, String> {
    let none = "hi.ai found no Chromium based browser to use. The setup page shows how to install one.";
    match default {
        Some(d) if drivable(&d.name) || drivable(&d.argv.join(" ")) => Ok(d),
        Some(d) => chosen.and_then(|c| usable.iter().find(|u| u.name == c)).cloned().ok_or_else(|| {
            if usable.is_empty() {
                format!("Your default browser is {}. hi.ai cannot fill pages in it. {none}", d.name)
            } else {
                format!("Your default browser is {}. hi.ai cannot fill pages in it. Pick one it can use: {}.", d.name, names(usable))
            }
        }),
        None => usable.first().cloned().ok_or_else(|| none.to_string()),
    }
}

/// what the page needs: the browser to start (or why none), and the browsers to pick from
pub fn current() -> (Result<Browser, String>, Vec<Browser>) {
    let u = usable(&std::env::var_os("PATH").unwrap_or_default());
    (decide(system_default(), &u, None), u)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hiai-browsers-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for (f, t) in files {
            std::fs::write(d.join(f), t).unwrap();
        }
        d
    }
    fn b(name: &str) -> Browser {
        Browser { name: name.into(), argv: vec![format!("/bin/{name}")] }
    }

    #[test]
    fn a_default_of_the_chromium_family_is_used_as_it_is() {
        let d = dir("brave", &[("brave-browser.desktop", "[Desktop Entry]\nName=Brave Web Browser\nExec=/opt/brave/brave-browser %U\n")]);
        let def = from_desktop("brave-browser.desktop", &[PathBuf::from("/nowhere"), d]);
        let got = decide(def.clone(), &[b("chromium")], None).unwrap();
        assert_eq!(got, Browser { name: "Brave Web Browser".into(), argv: vec!["/opt/brave/brave-browser".into()] });
    }

    #[test]
    fn a_default_hi_ai_cannot_drive_is_named_and_the_choices_listed() {
        let d = dir("fox", &[("firefox.desktop", "[Desktop Entry]\nName=Firefox\nExec=firefox %u\n")]);
        let def = from_desktop("firefox.desktop", &[d]);
        let e = decide(def.clone(), &[b("brave"), b("chromium")], None).unwrap_err();
        assert!(e.contains("default browser is Firefox") && e.contains("cannot fill pages") && e.contains("brave, chromium"), "{e}");
        assert!(decide(def.clone(), &[], None).unwrap_err().contains("found no Chromium based browser"));
        // the person's pick counts, and only a browser that was found
        assert_eq!(decide(def.clone(), &[b("brave"), b("chromium")], Some("chromium")).unwrap().name, "chromium");
        assert!(decide(def, &[b("brave")], Some("gone")).is_err());
    }

    #[test]
    fn a_missing_default_falls_back_to_the_first_browser_found() {
        let d = dir("none", &[]);
        assert_eq!(from_desktop("brave-browser.desktop", &[d]), None);
        assert_eq!(decide(None, &[b("brave"), b("chromium")], Some("chromium")).unwrap().name, "brave");
        assert!(decide(None, &[], None).is_err());
        // the pick never overrides a default that works
        assert_eq!(decide(Some(b("google-chrome")), &[b("brave")], Some("brave")).unwrap().name, "google-chrome");
    }

    #[test]
    fn exec_lines_lose_field_codes_and_keep_quoted_parts() {
        assert_eq!(split_exec(r#""/opt/My Browser/chrome" --profile "a \"b\"" %U"#), ["/opt/My Browser/chrome", "--profile", "a \"b\""]);
        assert_eq!(split_exec("flatpak run --command=brave com.brave.Browser @@u %U @@"), ["flatpak", "run", "--command=brave", "com.brave.Browser"]);
        assert_eq!(split_exec("x \"\" y"), ["x", "", "y"]);
    }

    #[test]
    fn the_macos_handler_is_read_from_the_https_entry() {
        let t = "(\n    {\n        LSHandlerRoleAll = \"com.apple.mail\";\n        LSHandlerURLScheme = mailto;\n    },\n    {\n        LSHandlerPreferredVersions =         {\n            LSHandlerRoleAll = \"-\";\n        };\n        LSHandlerRoleAll = \"com.Brave.Browser\";\n        LSHandlerURLScheme = https;\n    }\n)";
        assert_eq!(mac_bundle(t).as_deref(), Some("com.brave.browser"));
        assert_eq!(mac_bundle("(\n)"), None);
    }
}
