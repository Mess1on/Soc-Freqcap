// Application caps are intentionally resolved before the game handoff gate.
#[test]
fn app_mode_keeps_game_capped_and_charging_can_release_it() -> std::io::Result<()> {
    let m = Mirror::kin()?;
    std::fs::write(m.0.config(), format!("{CONF}CHG_UNCAP=1\n"))?;
    m.put("proc/33/cmdline", "dev.game")?;
    m.put(WM, "mCurrentFocus=Window{1 u0 dev.game/.Main}\n")?;
    m.put("data/adb/soc_freqcap/app_modes.conf", "dev.game=70:40\n")?;
    let mut d = Daemon::claim(&m.0)?;
    let mut s = crate::service::Sampler::default();
    let frame = m.observe(&mut d, &mut s)?;
    assert!(!frame.contains("state=game"), "{frame}");
    m.put("sys/class/power_supply/battery/status", "Charging\n")?;
    let charging = m.observe(&mut d, &mut s)?;
    assert!(charging.contains("reason=charging"), "{charging}");
    assert!(d.finish()?.is_empty());
    Ok(())
}
