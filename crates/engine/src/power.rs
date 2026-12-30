//! ¿El equipo está con batería?

#[cfg(target_os = "linux")]
pub(crate) fn on_battery() -> bool {
    on_battery_in(std::path::Path::new("/sys/class/power_supply"))
}

/// Por ahora solo se sabe en Linux.
#[cfg(not(target_os = "linux"))]
pub(crate) fn on_battery() -> bool {
    false
}

/// Con batería: hay una de equipo descargándose y ningún cargador conectado.
#[cfg(any(target_os = "linux", test))]
fn on_battery_in(dir: &std::path::Path) -> bool {
    let Ok(list) = std::fs::read_dir(dir) else { return false };
    let mut draining = false;
    for e in list.flatten() {
        let get = |n: &str| std::fs::read_to_string(e.path().join(n)).unwrap_or_default().trim().to_string();
        match get("type").as_str() {
            // `scope = Device` es la pila de un ratón o unos audífonos.
            "Battery" => draining |= get("scope") != "Device" && get("status") == "Discharging",
            "Mains" | "USB" if get("online") == "1" => return false,
            _ => {}
        }
    }
    draining
}

#[cfg(test)]
mod tests {
    use super::on_battery_in;

    #[test]
    fn distingue_el_cargador() {
        let d = tempfile::tempdir().unwrap();
        let put = |dev: &str, f: &str, v: &str| {
            std::fs::create_dir_all(d.path().join(dev)).unwrap();
            std::fs::write(d.path().join(dev).join(f), format!("{v}\n")).unwrap();
        };
        assert!(!on_battery_in(d.path()));
        put("raton", "type", "Battery");
        put("raton", "scope", "Device");
        put("raton", "status", "Discharging");
        assert!(!on_battery_in(d.path()));
        put("BAT0", "type", "Battery");
        put("BAT0", "status", "Discharging");
        put("AC", "type", "Mains");
        put("AC", "online", "0");
        assert!(on_battery_in(d.path()));
        put("AC", "online", "1");
        assert!(!on_battery_in(d.path()));
    }
}
