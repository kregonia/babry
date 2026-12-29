//! Babry 默认截图原生 HUD 外挂动态库（`libbabry_hud.so`）。
use babry_hud_default::DEFAULT_HUD_V1;
use babry_hud_protocol::BabryHudV1;

// 可选配色标记。旧宿主仍只查找原有的 v1 入口。
#[unsafe(export_name = "babry_default_graphite_v1")]
pub static GRAPHITE_PALETTE: u8 = 1;

#[unsafe(no_mangle)]
pub extern "C" fn babry_hud_v1() -> *const BabryHudV1 {
    &DEFAULT_HUD_V1
}

/// 兼容旧版 glibc（<= 2.39）：避免链接到 glibc 2.43 的 `acosf`/`atan2f` 符号版本。
#[cfg(target_env = "gnu")]
#[unsafe(no_mangle)]
extern "C" fn acosf(x: f32) -> f32 {
    if x.abs() > 1.0 {
        return f32::NAN;
    }
    let (x, root) = (
        f64::from(x),
        (1.0 - f64::from(x) * f64::from(x)).max(0.0).sqrt(),
    );
    let angle = if x >= 0.0 {
        root.atan2(x)
    } else {
        std::f64::consts::PI - root.atan2(-x)
    };
    angle as f32
}

#[cfg(target_env = "gnu")]
#[unsafe(no_mangle)]
extern "C" fn atan2f(y: f32, x: f32) -> f32 {
    f64::from(y).atan2(f64::from(x)) as f32
}
