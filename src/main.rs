#![windows_subsystem = "windows"]
mod input;
mod xiaomi_login;
use input::Edit;

use gpui::prelude::*;
use gpui::{
    div, img, px, radians, rgb, size, svg, App,
    Bounds, Context, ExternalPaths, FontWeight, Image, ImageFormat, Render, SharedString,
    Transformation, Window, WindowBounds, WindowKind, WindowOptions,
};
use gpui_platform::application;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

const WHITE: u32 = 0xffffff;
const FG: u32 = 0x1b1b1f;
const MUTED: u32 = 0x8b8b93;
const LINE: u32 = 0xececef;
const SOFT: u32 = 0xf4f4f6;
/// 仿 NekoDrop：开关/主按钮用深炭灰，不再用亮绿色
const CHARCOAL: u32 = 0x3f3f44;
const PRIMARY: u32 = 0x2c2c33;
const LANZOU_URL: &str = "https://niustark.lanzoue.com/b00b64pdwd";
const LANZOU_CODE: &str = "9527";

/// 雷达扫描动画起点（由主窗口轮询定时器按 30fps 驱动重绘）
static RADAR_START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();


/// NekoDrop 16×16 设备图标（icons.ts 1:1 复刻），渲染时用 text_color 着色
const SVG_PHONE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><rect x="4.3" y="1.4" width="7.4" height="13.2" rx="1.6"/><path d="M7 12.4h2"/></g></svg>"##;
const SVG_TABLET: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><rect x="1.4" y="3" width="13.2" height="10" rx="1.6"/><path d="M6.8 11.3h2.4"/></g></svg>"##;
const SVG_LAPTOP: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="10" height="7.4" rx="1"/><path d="M1.3 12.8h13.4"/></g></svg>"##;
const SVG_DESKTOP: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><rect x="1.6" y="2.2" width="12.8" height="8.8" rx="1.1"/><path d="M8 11v2.6M5.2 13.8h5.6"/></g></svg>"##;

// ---- NekoDrop 导航/通用图标（16×16，1:1 复刻）----
const SVG_MENU: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.4" stroke-linecap="round"><path d="M2.6 4.2h10.8M2.6 8h10.8M2.6 11.8h10.8"/></g></svg>"##;
const SVG_HOME: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><path d="M2.2 7.4L8 2.5l5.8 4.9v5.4c0 .6-.5 1-1 1H3.2c-.6 0-1-.4-1-1z"/><path d="M6.3 13.8V9.2h3.4v4.6"/></g></svg>"##;
const SVG_SETTINGS: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><path d="M6.9 1.6h2.2l.4 1.8 1.2.7 1.8-.6 1.1 1.9-1.4 1.3v1.4l1.4 1.3-1.1 1.9-1.8-.6-1.2.7-.4 1.8H6.9l-.4-1.8-1.2-.7-1.8.6-1.1-1.9 1.4-1.3V7.3L1.4 6l1.1-1.9 1.8.6 1.2-.7z"/><circle cx="8" cy="8" r="2"/></g></svg>"##;
const SVG_TRANSFER: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><path d="M2 5.4h11.6M10.8 2.6l2.8 2.8-2.8 2.8"/><path d="M14 10.6H2.4M5.2 7.8L2.4 10.6l2.8 2.8"/></g></svg>"##;
const SVG_INFO: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round"><circle cx="8" cy="8" r="6.3"/><path d="M8 7.2v4.1"/></g><circle cx="8" cy="4.9" r=".9" fill="#000"/></svg>"##;
const SVG_CLOSE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round"><path d="M3.5 3.5l9 9M12.5 3.5l-9 9"/></g></svg>"##;
const SVG_NIU_LOGO: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256"><path fill="#000" fill-rule="evenodd" d="M54 41L54 42L53 42L53 43L52 43L52 44L51 44L51 45L50 45L50 46L49 46L49 47L48 47L48 48L47 48L47 50L46 50L46 52L45 52L45 54L44 54L44 56L43 56L43 60L42 60L42 71L43 71L43 75L44 75L44 78L45 78L45 80L46 80L46 83L47 83L47 84L48 84L48 86L49 86L49 87L50 87L50 89L51 89L51 91L40 91L40 92L35 92L35 93L32 93L32 94L30 94L30 95L29 95L29 97L30 97L30 99L31 99L31 100L32 100L32 102L33 102L33 103L34 103L34 105L35 105L35 106L36 106L36 107L37 107L37 108L38 108L38 109L40 109L40 110L41 110L41 111L43 111L43 112L45 112L45 113L47 113L47 114L49 114L49 115L53 115L53 116L70 116L70 117L71 117L71 121L72 121L72 124L73 124L73 128L74 128L74 131L75 131L75 133L76 133L76 136L77 136L77 139L78 139L78 141L79 141L79 144L80 144L80 145L81 145L81 148L82 148L82 150L83 150L83 152L84 152L84 154L85 154L85 156L86 156L86 158L87 158L87 160L88 160L88 161L89 161L89 163L90 163L90 165L91 165L91 167L92 167L92 168L93 168L93 169L94 169L94 171L95 171L95 173L96 173L96 174L97 174L97 175L96 175L96 176L95 176L95 178L94 178L94 179L93 179L93 180L92 180L92 181L91 181L91 182L90 182L90 183L89 183L89 184L88 184L88 185L87 185L87 186L86 186L86 187L85 187L85 189L84 189L84 196L85 196L85 200L86 200L86 203L87 203L87 206L88 206L88 208L89 208L89 210L90 210L90 211L91 211L91 213L92 213L92 214L93 214L93 215L94 215L94 216L95 216L95 218L97 218L97 219L98 219L98 220L99 220L99 221L101 221L101 222L102 222L102 223L157 223L157 222L159 222L159 221L160 221L160 220L162 220L162 219L163 219L163 218L164 218L164 217L165 217L165 216L166 216L166 215L167 215L167 213L168 213L168 212L169 212L169 210L170 210L170 209L171 209L171 207L172 207L172 204L173 204L173 201L174 201L174 197L175 197L175 191L176 191L176 189L175 189L175 188L174 188L174 187L173 187L173 186L172 186L172 185L171 185L171 184L170 184L170 183L169 183L169 182L168 182L168 180L166 180L166 179L165 179L165 177L164 177L164 176L163 176L163 175L162 175L162 174L163 174L163 172L164 172L164 171L165 171L165 169L166 169L166 168L167 168L167 166L168 166L168 164L169 164L169 163L170 163L170 161L171 161L171 159L172 159L172 157L173 157L173 156L174 156L174 154L175 154L175 152L176 152L176 150L177 150L177 148L178 148L178 145L179 145L179 143L180 143L180 141L181 141L181 138L182 138L182 135L183 135L183 133L184 133L184 130L185 130L185 127L186 127L186 123L187 123L187 120L188 120L188 116L203 116L203 115L207 115L207 114L209 114L209 113L211 113L211 112L213 112L213 111L215 111L215 110L216 110L216 109L217 109L217 108L219 108L219 107L220 107L220 106L221 106L221 104L222 104L222 103L223 103L223 102L224 102L224 100L225 100L225 98L226 98L226 96L227 96L227 95L226 95L226 94L223 94L223 93L220 93L220 92L216 92L216 91L204 91L204 89L205 89L205 88L206 88L206 87L207 87L207 85L208 85L208 83L209 83L209 81L210 81L210 79L211 79L211 77L212 77L212 72L213 72L213 60L212 60L212 55L211 55L211 53L210 53L210 51L209 51L209 49L208 49L208 48L207 48L207 46L206 46L206 45L205 45L205 44L204 44L204 43L203 43L203 42L202 42L202 41L199 41L199 42L197 42L197 43L196 43L196 44L194 44L194 45L192 45L192 52L191 52L191 57L190 57L190 60L189 60L189 62L188 62L188 63L187 63L187 65L186 65L186 66L185 66L185 67L184 67L184 68L183 68L183 69L182 69L182 70L181 70L181 71L180 71L180 72L178 72L178 73L177 73L177 74L175 74L175 75L174 75L174 76L172 76L172 77L170 77L170 78L169 78L169 79L167 79L167 80L165 80L165 81L163 81L163 82L92 82L92 81L90 81L90 80L88 80L88 79L86 79L86 78L85 78L85 77L83 77L83 76L81 76L81 75L80 75L80 74L78 74L78 73L77 73L77 72L76 72L76 71L74 71L74 70L73 70L73 69L72 69L72 68L71 68L71 67L70 67L70 66L69 66L69 65L68 65L68 63L67 63L67 61L66 61L66 59L65 59L65 56L64 56L64 46L63 46L63 45L62 45L62 44L60 44L60 43L58 43L58 42L57 42L57 41ZM54 60L55 60L55 64L56 64L56 66L57 66L57 68L58 68L58 69L59 69L59 71L60 71L60 72L61 72L61 73L62 73L62 74L63 74L63 75L64 75L64 76L65 76L65 77L66 77L66 78L67 78L67 79L69 79L69 80L70 80L70 81L72 81L72 82L73 82L73 83L75 83L75 84L76 84L76 85L78 85L78 87L77 87L77 89L76 89L76 91L75 91L75 93L74 93L74 94L73 94L73 93L71 93L71 92L69 92L69 91L68 91L68 90L66 90L66 89L65 89L65 88L64 88L64 87L63 87L63 86L62 86L62 85L61 85L61 84L60 84L60 83L59 83L59 82L58 82L58 80L57 80L57 79L56 79L56 77L55 77L55 75L54 75L54 71L53 71L53 61L54 61ZM201 60L202 60L202 63L203 63L203 69L202 69L202 73L201 73L201 76L200 76L200 78L199 78L199 79L198 79L198 81L197 81L197 82L196 82L196 83L195 83L195 84L194 84L194 85L193 85L193 86L192 86L192 87L191 87L191 88L190 88L190 89L189 89L189 90L187 90L187 91L186 91L186 92L184 92L184 93L182 93L182 94L181 94L181 93L180 93L180 91L179 91L179 89L178 89L178 87L177 87L177 85L179 85L179 84L181 84L181 83L182 83L182 82L184 82L184 81L185 81L185 80L187 80L187 79L188 79L188 78L189 78L189 77L190 77L190 76L191 76L191 75L193 75L193 74L194 74L194 72L195 72L195 71L196 71L196 70L197 70L197 68L198 68L198 67L199 67L199 64L200 64L200 61L201 61ZM92 117L104 117L104 118L107 118L107 119L109 119L109 120L110 120L110 121L111 121L111 122L112 122L112 123L113 123L113 124L114 124L114 126L115 126L115 127L116 127L116 129L117 129L117 131L97 131L97 130L95 130L95 129L94 129L94 127L93 127L93 124L92 124L92 119L91 119L91 118L92 118ZM156 117L168 117L168 118L169 118L169 121L168 121L168 126L167 126L167 128L166 128L166 129L165 129L165 130L164 130L164 131L145 131L145 132L144 132L144 131L143 131L143 129L144 129L144 128L145 128L145 126L146 126L146 125L147 125L147 123L148 123L148 122L149 122L149 121L150 121L150 120L151 120L151 119L153 119L153 118L156 118ZM106 185L153 185L153 186L154 186L154 187L155 187L155 188L156 188L156 189L157 189L157 190L158 190L158 192L159 192L159 193L160 193L160 198L159 198L159 201L158 201L158 202L157 202L157 204L156 204L156 205L155 205L155 206L154 206L154 207L153 207L153 208L152 208L152 209L107 209L107 208L106 208L106 207L105 207L105 206L104 206L104 205L103 205L103 204L102 204L102 202L101 202L101 201L100 201L100 198L99 198L99 193L100 193L100 192L101 192L101 191L102 191L102 190L103 190L103 189L104 189L104 188L105 188L105 186L106 186ZM111 189L111 192L110 192L110 198L111 198L111 200L112 200L112 201L114 201L114 202L116 202L116 203L121 203L121 204L123 204L123 198L122 198L122 196L121 196L121 194L120 194L120 193L119 193L119 192L118 192L118 191L117 191L117 190L115 190L115 189ZM145 189L145 190L143 190L143 191L141 191L141 192L140 192L140 193L139 193L139 195L138 195L138 196L137 196L137 199L136 199L136 204L139 204L139 203L143 203L143 202L145 202L145 201L147 201L147 200L148 200L148 198L149 198L149 192L148 192L148 189Z"/></svg>"##;
const SVG_RADAR_SWEEP: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 240 240" width="240" height="240"><path d="M120 120 L144.5 4.6 A118 118 0 0 1 157.4 8.1 Z" fill="#2c2c33" fill-opacity="0.045"/><path d="M120 120 L157.4 8.1 A118 118 0 0 1 169.9 13.1 Z" fill="#2c2c33" fill-opacity="0.060"/><path d="M120 120 L169.9 13.1 A118 118 0 0 1 181.7 19.4 Z" fill="#2c2c33" fill-opacity="0.075"/><path d="M120 120 L181.7 19.4 A118 118 0 0 1 192.6 27.0 Z" fill="#2c2c33" fill-opacity="0.090"/><path d="M120 120 L192.6 27.0 A118 118 0 0 1 202.7 35.8 Z" fill="#2c2c33" fill-opacity="0.105"/><path d="M120 120 L202.7 35.8 A118 118 0 0 1 211.7 45.7 Z" fill="#2c2c33" fill-opacity="0.120"/><path d="M120 120 L211.7 45.7 A118 118 0 0 1 219.5 56.6 Z" fill="#2c2c33" fill-opacity="0.135"/><path d="M120 120 L219.5 56.6 A118 118 0 0 1 226.1 68.3 Z" fill="#2c2c33" fill-opacity="0.150"/><path d="M120 120 L226.1 68.3 A118 118 0 0 1 231.2 80.6 Z" fill="#2c2c33" fill-opacity="0.165"/><path d="M120 120 L231.2 80.6 A118 118 0 0 1 235.0 93.5 Z" fill="#2c2c33" fill-opacity="0.180"/><path d="M120 120 L235.0 93.5 A118 118 0 0 1 237.2 106.6 Z" fill="#2c2c33" fill-opacity="0.200"/><path d="M120 120 L237.2 106.6 A118 118 0 0 1 238.0 120.0 Z" fill="#2c2c33" fill-opacity="0.220"/><path d="M120 120 L238 120" stroke="#2c2c33" stroke-opacity="0.55" stroke-width="1.6"/></svg>"##;
const SVG_RECEIVED: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><path d="M8 1.5v10m-4-4 4 4 4-4M3 14h10" fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/></svg>"##;
const SVG_SENT: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><path d="M8 12V2m-4 4 4-4 4 4M3 14h10" fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/></svg>"##;
const SVG_COPY: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><rect x="5.2" y="5.2" width="8.6" height="8.6" rx="1.4"/><path d="M10.8 5.2V3.6c0-.8-.6-1.4-1.4-1.4H3.6c-.8 0-1.4.6-1.4 1.4v5.8c0 .8.6 1.4 1.4 1.4h1.6"/></g></svg>"##;
const SVG_ADD: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round"><path d="M8 2.6v10.8M2.6 8h10.8"/></g></svg>"##;
const SVG_PASTE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><g fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="2.6" width="10" height="11.8" rx="1.4"/><path d="M6 2.6V1.8h4v.8M6 2.6h4v1.4H6z"/></g></svg>"##;

fn nav_svg(data: &'static str, size_px: f32, color: u32) -> impl IntoElement {
    svg()
        .data(data.as_bytes())
        .size(px(size_px))
        .text_color(rgb(color))
}

/// "auto" 在 NekoDrop 里按笔记本处理
fn host_kind(choice: &str) -> &'static str {
    match choice {
        "desktop" => "desktop",
        _ => "laptop",
    }
}

/// 设备图标（NekoDrop 的 deviceKindIcon）：laptop / desktop / tablet / phone
fn device_svg(kind: &str, size_px: f32, color: u32) -> impl IntoElement {
    let data: &'static str = match kind {
        "desktop" => SVG_DESKTOP,
        "laptop" => SVG_LAPTOP,
        "tablet" => SVG_TABLET,
        _ => SVG_PHONE,
    };
    svg()
        .data(data.as_bytes())
        .size(px(size_px))
        .text_color(rgb(color))
}

/// 判断对端是平板还是手机（用于 1:1 复刻的 tablet / phone 图标）
fn peer_kind(p: &PeerInfo) -> &'static str {
    let m = p.model.to_ascii_lowercase();
    let n = p.name.to_ascii_lowercase();
    if m.contains("tablet") || m.contains("pad") || n.contains("pad") || n.contains("tablet") {
        "tablet"
    } else {
        "phone"
    }
}

const TAG_HW: u8 = 1;
const TAG_MI: u8 = 2;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Home,
    Transfer,
    General,
    About,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    device_name: String,
    folder: String,
    huawei: bool,
    xiaomi: bool,
    /// 本机图标：auto | desktop | laptop
    device_icon: String,
    /// 进度旁显示每秒传输量
    show_speed: bool,
    /// 拖动文件时显示悬浮窗
    drag_float: bool,
    /// 默认停靠位置：right | left | top | bottom
    dock_edge: String,
    /// 默认发送设备（peer id 列表）
    default_devices: Vec<String>,
    /// 自动接收：off | contacts | all
    auto_accept: String,
    /// 始终允许的设备（peer id 列表）
    always_allow: Vec<String>,
    /// 收到文件后：自动复制收到的文本
    copy_received_text: bool,
    /// 收到文件后：保留文件时间
    keep_file_time: bool,
    /// 收到文件后：按文件类型分类
    sort_files: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            device_name: "牛投".into(),
            folder: r"D:\Backup\Downloads\Niudrop".into(),
            huawei: true,
            xiaomi: true,
            device_icon: "auto".into(),
            show_speed: true,
            drag_float: true,
            dock_edge: "right".into(),
            default_devices: Vec::new(),
            auto_accept: "off".into(),
            always_allow: Vec::new(),
            copy_received_text: false,
            keep_file_time: false,
            sort_files: false,
        }
    }
}

#[derive(Clone)]
struct PeerInfo {
    id: String,
    name: String,
    model: String,
    proto: &'static str, // "huawei" | "xiaomi"
}

#[derive(Clone)]
struct HistItem {
    name: String,
    folder: String,
    peer: String,
    path: String,
    /// 0 = 收到, 1 = 发出
    dir: u8,
}

struct Incoming {
    id: String,
    sender: String,
    total: u64,
    done: u64,
    count: usize,
    state: u8, // 0 = 等待确认, 1 = 已接受/传输中
    proto: &'static str, // "huawei" | "xiaomi"，来自发起 asked 事件的 worker
    speed: f64,
    sample: Option<(u64, std::time::Instant)>,
}

fn config_dir() -> PathBuf {
    // 配置放程序所在目录，不写 C 盘用户目录
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn load_settings() -> Settings {
    let p = config_dir().join("settings.json");
    let mut s = std::fs::read_to_string(p)
        .ok()
        .and_then(|text| serde_json::from_str::<Settings>(&text).ok())
        .unwrap_or_default();
    if s.folder.eq_ignore_ascii_case(r"D:\Backup\Downloads\niudrop") {
        s.folder = r"D:\Backup\Downloads\Niudrop".into();
    }
    // 默认发送设备只保留一个：多选时取最近设置的那一个
    if s.default_devices.len() > 1 {
        if let Some(last) = s.default_devices.last().cloned() {
            s.default_devices = vec![last];
        }
    }
    s
}

fn save_settings(s: &Settings) {
    let dir = config_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(text) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(dir.join("settings.json"), text);
    }
}

fn local_ipv4() -> Option<Ipv4Addr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    if s.connect("8.8.8.8:80").is_err() {
        let _ = s.connect("223.5.5.5:80");
    }
    match s.local_addr().ok()? {
        std::net::SocketAddr::V4(v4) => Some(*v4.ip()),
        _ => None,
    }
}

/// 选择接收文件夹（Windows 原生文件夹选择框）
#[cfg(windows)]
fn pick_folder_async(owner: isize, tx: Sender<(u8, Value)>) {
    // 放到独立 STA 线程里调用 Shell 文件夹选择框，避免与 GPUI 主线程的 COM/渲染环境冲突；
    // 不阻塞主线程，选完通过事件队列回传路径
    std::thread::spawn(move || unsafe {
        use windows_sys::Win32::UI::Shell::{
            BIF_EDITBOX, BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW, ILFree,
            SHBrowseForFolderW, SHGetPathFromIDListW,
        };
        #[link(name = "ole32")]
        unsafe extern "system" {
            fn CoInitializeEx(pv_reserved: *const core::ffi::c_void, co_init: u32) -> i32;
            fn CoUninitialize();
        }
        let hr = CoInitializeEx(std::ptr::null(), 0x2);
        let title: Vec<u16> = "选择接收文件夹".encode_utf16().chain(std::iter::once(0)).collect();
        let mut display = [0u16; 260];
        let mut bi: BROWSEINFOW = std::mem::zeroed();
        bi.hwndOwner = owner as windows_sys::Win32::Foundation::HWND;
        bi.pszDisplayName = display.as_mut_ptr();
        bi.lpszTitle = title.as_ptr();
        bi.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE | BIF_EDITBOX;
        let pidl = SHBrowseForFolderW(&bi);
        let result = if pidl.is_null() {
            String::new()
        } else {
            let mut buf = [0u16; 260];
            let ok = SHGetPathFromIDListW(pidl, buf.as_mut_ptr());
            ILFree(pidl as *const _);
            if ok == 0 {
                String::new()
            } else {
                let len = buf.iter().position(|&c| c == 0).unwrap_or(0);
                String::from_utf16_lossy(&buf[..len])
            }
        };
        if hr >= 0 {
            CoUninitialize();
        }
        let _ = tx.send((0, json!({"event": "folder_picked", "path": result})));
    });
}

#[cfg(not(windows))]
fn pick_folder_async(_owner: isize, _tx: Sender<(u8, Value)>) {}

fn worker_exe(name: &str) -> PathBuf {
    // 安装版：worker 与主程序同目录，由安装包一起部署
    let exe = std::env::current_exe().unwrap_or_default();
    exe.parent().unwrap_or(std::path::Path::new(".")).join(name)
}

fn spawn_worker(
    exe: &PathBuf,
    args: &[String],
    tag: u8,
    tx: Sender<(u8, Value)>,
) -> Result<(Child, ChildStdin), String> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let stdin = child.stdin.take().ok_or("无法打开子进程 stdin")?;
    let stdout = child.stdout.take().ok_or("无法打开子进程 stdout")?;
    let stderr = child.stderr.take();
    let tx_out = tx.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                let _ = tx_out.send((tag, v));
            }
        }
    });
    if let Some(err) = stderr {
        let tx_err = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                let _ = tx_err.send((tag, json!({"event":"log","message":line})));
            }
        });
    }
    Ok((child, stdin))
}

struct NiuDrop {
    page: Page,
    settings: Settings,
    ip: Option<Ipv4Addr>,
    prefix: u8,
    peers: Vec<PeerInfo>,
    history: Vec<HistItem>,
    incoming: Option<Incoming>,
    notice: String,
    /// 关于页“检查更新”的结果提示
    about_update_msg: String,
    hw_status: String,
    mi_status: String,
    hw_child: Option<Child>,
    hw_in: Option<ChildStdin>,
    mi_child: Option<Child>,
    mi_in: Option<ChildStdin>,
    rx: Receiver<(u8, Value)>,
    tx: Sender<(u8, Value)>,
    name_edit: gpui::Entity<Edit>,
    folder_edit: gpui::Entity<Edit>,
    demo_peer: bool,
    send_speed: f64,
    send_sample: Option<(u64, std::time::Instant)>,
    send_active: bool,
    send_asking: bool,
    send_done: u64,
    send_total: u64,
    send_peer: String,
    selected_default: Option<String>,
    docked: bool,
    rail_open: bool,
    hist_tab: u8,
    show_all_history: bool,
    pending_send: Option<(String, Vec<String>)>,
    hw_last_try: Option<std::time::Instant>,
    mi_last_try: Option<std::time::Instant>,
    mi_logging_in: bool,
    mi_qr: Option<std::sync::Arc<Image>>,
    mi_error: String,
    saved_at: Option<std::time::Instant>,
    /// 新版本提示（tag、发布页链接、是否预览版）
    update_info: Option<(String, String, bool)>,
    update_dismissed: bool,
    activation_sub: Option<gpui::Subscription>,
}

impl NiuDrop {
    fn cmd_to(&mut self, proto: &str, v: Value) {
        let slot = if proto == "huawei" {
            self.hw_in.as_mut()
        } else {
            self.mi_in.as_mut()
        };
        if let Some(w) = slot {
            let _ = writeln!(w, "{v}");
            let _ = w.flush();
        }
    }

    fn stop_huawei(&mut self) {
        if let Some(mut w) = self.hw_in.take() {
            let _ = writeln!(w, "{}", json!({"do":"quit"}));
        }
        if let Some(mut c) = self.hw_child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn stop_xiaomi(&mut self) {
        if let Some(mut w) = self.mi_in.take() {
            let _ = writeln!(w, "{}", json!({"do":"quit"}));
        }
        if let Some(mut c) = self.mi_child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn start_huawei(&mut self, cx: &mut Context<Self>) {
        self.stop_huawei();
        self.hw_last_try = Some(std::time::Instant::now());
        let Some(ip) = self.ip else {
            self.hw_status = "未找到局域网 IPv4 地址".into();
            return;
        };
        let exe = worker_exe("nekodrop-huaweishare.exe");
        if !exe.exists() {
            self.hw_status = "缺少 nekodrop-huaweishare.exe".into();
            return;
        }
        let _ = std::fs::create_dir_all(&self.settings.folder);
        let args = vec![
            "--name".to_string(),
            self.settings.device_name.clone(),
            "--folder".to_string(),
            self.settings.folder.clone(),
            "--address".to_string(),
            ip.to_string(),
            "--prefix".to_string(),
            self.prefix.to_string(),
        ];
        match spawn_worker(&exe, &args, TAG_HW, self.tx.clone()) {
            Ok((c, w)) => {
                self.hw_child = Some(c);
                self.hw_in = Some(w);
                let cfg = json!({"do":"config","values":{"discoverable": true}});
                self.cmd_to("huawei", cfg);
                self.cmd_to("huawei", json!({"do":"look","on":true}));
                self.hw_status = "运行中（UDP 5684 / TCP 38791）".into();
            }
            Err(e) => self.hw_status = format!("启动失败: {e}"),
        }
        cx.notify();
    }

    fn start_xiaomi(&mut self, cx: &mut Context<Self>) {
        self.stop_xiaomi();
        self.mi_last_try = Some(std::time::Instant::now());
        let Some(ip) = self.ip else {
            self.mi_status = "未找到局域网 IPv4 地址".into();
            return;
        };
        let exe = worker_exe("nekodrop-xiaomi.exe");
        if !exe.exists() {
            self.mi_status = "缺少 nekodrop-xiaomi.exe".into();
            return;
        }
        if !xiaomi_login::signed_in() {
            self.mi_status = "未登录，点击扫码登录".into();
            cx.notify();
            return;
        }
        let _ = std::fs::create_dir_all(&self.settings.folder);
        let args = vec![
            "--address".to_string(),
            ip.to_string(),
            "--prefix".to_string(),
            self.prefix.to_string(),
            "--name".to_string(),
            self.settings.device_name.clone(),
            "--folder".to_string(),
            self.settings.folder.clone(),
            "--lyra".to_string(),
        ];
        match spawn_worker(&exe, &args, TAG_MI, self.tx.clone()) {
            Ok((c, w)) => {
                self.mi_child = Some(c);
                self.mi_in = Some(w);
                self.mi_status = "运行中（mDNS Lyra）".into();
            }
            Err(e) => self.mi_status = format!("启动失败: {e}"),
        }
        cx.notify();
    }

    fn apply_transfer_switches(&mut self, cx: &mut Context<Self>) {
        save_settings(&self.settings);
        if self.settings.huawei && self.hw_child.is_none() {
            self.start_huawei(cx);
        } else if !self.settings.huawei {
            self.stop_huawei();
            self.hw_status = "已关闭".into();
        }
        if self.settings.xiaomi && self.mi_child.is_none() && xiaomi_login::signed_in() {
            self.start_xiaomi(cx);
        } else if !self.settings.xiaomi {
            self.stop_xiaomi();
            self.mi_status = "已关闭".into();
        }
        cx.notify();
    }

    fn send_dropped_files(&mut self, files: Vec<String>, cx: &mut Context<Self>) {
        if files.is_empty() {
            return;
        }
        let defaults = self.settings.default_devices.clone();
        let mut targets: Vec<PeerInfo> = if defaults.is_empty() {
            Vec::new()
        } else {
            self.peers
                .iter()
                .filter(|p| defaults.contains(&p.id))
                .cloned()
                .collect()
        };
        if targets.is_empty() {
            targets = self.peers.first().cloned().into_iter().collect();
        }
        if targets.is_empty() {
            self.notice = "没有已发现的设备，先把手机/平板打开互传".into();
            cx.notify();
            return;
        }
        for peer in targets {
            self.send_files(peer.proto, peer.id.clone(), files.clone(), cx);
        }
    }

    /// 右键设备：设为唯一的默认发送设备；再次右键取消
    fn toggle_default_device(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        if self.settings.default_devices.iter().any(|x| x == id) {
            self.settings.default_devices.retain(|x| x != id);
            self.notice = format!("已取消默认发送设备：{name}");
        } else {
            self.settings.default_devices.clear();
            self.settings.default_devices.push(id.to_string());
            self.notice = format!("已设为默认发送设备：{name}");
        }
        save_settings(&self.settings);
        cx.notify();
    }

    fn send_files(&mut self, proto: &str, peer_id: String, files: Vec<String>, cx: &mut Context<Self>) {
        let id = format!(
            "send-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        );
        let peer_name = self
            .peers
            .iter()
            .find(|p| p.id == peer_id)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| peer_id.clone());
        self.pending_send = Some((peer_name.clone(), files.clone()));
        self.send_active = true;
        self.send_asking = true;
        self.send_done = 0;
        self.send_total = 0;
        self.send_peer = peer_name;
        self.send_speed = 0.0;
        self.send_sample = None;
        self.cmd_to(
            proto,
            json!({"do":"send","id":id,"peer":peer_id,"files":files}),
        );
        self.notice = format!("正在发送 {} 个文件…", files.len());
        cx.notify();
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        while let Ok((tag, v)) = self.rx.try_recv() {
            let event = v["event"].as_str().unwrap_or("");
            match event {
                "peer" => {
                    let id = v["id"].as_str().unwrap_or_default().to_string();
                    let name = v["name"].as_str().unwrap_or("设备").to_string();
                    let model = v["model"].as_str().unwrap_or("").to_string();
                    let proto: &'static str = if tag == TAG_HW { "huawei" } else { "xiaomi" };
                    if let Some(p) = self.peers.iter_mut().find(|p| p.id == id) {
                        p.name = name;
                        p.model = model;
                    } else {
                        self.peers.push(PeerInfo {
                            id,
                            name,
                            model,
                            proto,
                        });
                    }
                }
                "folder_picked" => {
                    #[cfg(windows)]
                    tray::set_dialog_open(false);
                    let p = v["path"].as_str().unwrap_or("");
                    if !p.is_empty() {
                        self.folder_edit.update(cx, |e, _| e.reset(p.to_string()));
                        if self.settings.folder != p {
                            self.settings.folder = p.to_string();
                            save_settings(&self.settings);
                            self.stop_huawei();
                            self.stop_xiaomi();
                            self.hw_child = None;
                            self.mi_child = None;
                            self.apply_transfer_switches(cx);
                            self.notice = format!("接收文件夹已更改为 {p}");
                        }
                    }
                }
                "update_result" => {
                    let msg = v["msg"].as_str().unwrap_or_default().to_string();
                    if !msg.is_empty() {
                        self.notice = msg.clone();
                        self.about_update_msg = msg;
                    }
                }
                "update" => {
                    let tag = v["tag"].as_str().unwrap_or_default().to_string();
                    let url = v["url"]
                        .as_str()
                        .unwrap_or("https://github.com/niustark/Niudrop/releases")
                        .to_string();
                    let pre = v["prerelease"].as_bool().unwrap_or(false);
                    if !tag.is_empty() {
                        self.update_info = Some((tag, url, pre));
                        self.update_dismissed = false;
                    }
                }
                "peer_gone" => {
                    let id = v["id"].as_str().unwrap_or_default();
                    self.peers.retain(|p| p.id != id);
                }
                "asked" => {
                    let id = v["id"].as_str().unwrap_or_default().to_string();
                    let sender = v["sender"].as_str().unwrap_or("设备").to_string();
                    let total = v["total"].as_u64().unwrap_or(0);
                    let count = v["files"].as_array().map(|a| a.len()).unwrap_or(0);
                    let proto: &'static str = if tag == TAG_HW { "huawei" } else { "xiaomi" };
                    // 上一张确认卡还没处理就被新请求覆盖时，先替它拒绝，避免对面干等
                    if let Some(old) = self.incoming.take() {
                        if old.state == 0 {
                            self.cmd_to(old.proto, json!({"do":"answer","id":old.id,"accept":false}));
                        }
                    }
                    self.incoming = Some(Incoming {
                        id,
                        sender,
                        total,
                        done: 0,
                        count,
                        state: 0,
                        proto,
                        speed: 0.0,
                        sample: None,
                    });
                    // 自动接收策略
                    let id2 = self.incoming.as_ref().map(|i| i.id.clone()).unwrap_or_default();
                    let peer_id = v["peer"].as_str().unwrap_or_default();
                    let sender_now = self.incoming.as_ref().map(|i| i.sender.clone()).unwrap_or_default();
                    let allowed = self.settings.always_allow.iter().any(|x| {
                        x == &sender_now || x == peer_id || Some(x.as_str()) == v["address"].as_str()
                    });
                    let auto = self.settings.auto_accept == "all"
                        || (self.settings.auto_accept == "contacts" && allowed)
                        || allowed;
                    if auto {
                        self.cmd_to(proto, json!({"do":"answer","id":id2,"accept":true}));
                        if let Some(inc) = self.incoming.as_mut() {
                            inc.state = 1;
                        }
                    }
                }
                "incoming" => {
                    if let Some(inc) = self.incoming.as_mut() {
                        if inc.id == v["id"].as_str().unwrap_or_default() {
                            let done = v["done"].as_u64().unwrap_or(0);
                            let now = std::time::Instant::now();
                            match inc.sample {
                                Some((prev_done, prev_t)) => {
                                    let dt = now.duration_since(prev_t).as_secs_f64();
                                    if dt >= 0.25 && done >= prev_done {
                                        inc.speed = (done - prev_done) as f64 / dt;
                                        inc.sample = Some((done, now));
                                    }
                                }
                                None => inc.sample = Some((done, now)),
                            }
                            inc.done = done;
                            inc.total = v["total"].as_u64().unwrap_or(inc.total);
                            inc.state = 1;
                        }
                    }
                }
                "stored" => {
                    let names: Vec<String> = v["names"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(String::from))
                                .collect()
                        })
                        .unwrap_or_default();
                    let folder = v["folder"]
                        .as_str()
                        .unwrap_or(&self.settings.folder)
                        .to_string();
                    let sender = self
                        .incoming
                        .as_ref()
                        .map(|i| i.sender.clone())
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| "附近设备".into());
                    let sorted = if self.settings.sort_files {
                        organize_received(&folder, &names)
                    } else {
                        names
                            .iter()
                            .map(|n| (n.clone(), std::path::Path::new(&folder).join(n).to_string_lossy().to_string()))
                            .collect()
                    };
                    for (n, full) in sorted.iter().take(20) {
                        // 自动复制收到的文本：收到纯文本文件时写入剪贴板
                        if self.settings.copy_received_text {
                            let ext = std::path::Path::new(n.as_str())
                                .extension()
                                .and_then(|e| e.to_str())
                                .map(|e| e.to_ascii_lowercase());
                            if matches!(ext.as_deref(), Some("txt" | "text" | "md" | "log")) {
                                if let Ok(meta) = std::fs::metadata(full) {
                                    if meta.len() <= 512 * 1024 {
                                        if let Ok(text) = std::fs::read_to_string(full) {
                                            cx.write_to_clipboard(
                                                gpui::ClipboardItem::new_string(text),
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        self.history.insert(
                            0,
                            HistItem {
                                name: n.clone(),
                                folder: folder.clone(),
                                peer: sender.clone(),
                                path: full.clone(),
                                dir: 0,
                            },
                        );
                    }
                    if self.history.len() > 50 {
                        self.history.truncate(50);
                    }
                    if self.incoming.as_ref().is_some_and(|inc| Some(inc.id.as_str()) == v["id"].as_str() || v["id"].is_null()) {
                        self.incoming = None;
                    }
                    self.notice = format!("已收到 {} 个文件 → {}", names.len().max(1), folder);
                }
                "lost" => {
                    if self.incoming.as_ref().is_none_or(|inc| Some(inc.id.as_str()) == v["id"].as_str() || v["id"].is_null()) {
                        self.incoming = None;
                    }
                    self.notice = format!(
                        "传输取消或中断: {}",
                        v["reason"].as_str().unwrap_or("")
                    );
                }
                "busy" => {}
                "send" => {
                    let state = v["state"].as_str().unwrap_or("");
                    if state != "sending" && state != "asking" {
                        self.send_sample = None;
                        self.send_speed = 0.0;
                    }
                    match state {
                        "asking" => {
                            self.send_active = true;
                            self.send_asking = true;
                            self.send_done = 0;
                            self.send_total = 0;
                        }
                        "sending" => {
                            self.send_active = true;
                            self.send_asking = false;
                        }
                        _ => {
                            self.send_active = false;
                            self.send_asking = false;
                        }
                    }
                    self.notice = match state {
                        "asking" => "等待对方确认…".into(),
                        "sending" => {
                            let d = v["done"].as_u64().unwrap_or(0);
                            let t = v["total"].as_u64().unwrap_or(0);
                            self.send_done = d;
                            self.send_total = t;
                            let now = std::time::Instant::now();
                            match self.send_sample {
                                Some((pd, pt)) => {
                                    let dt = now.duration_since(pt).as_secs_f64();
                                    if dt >= 0.25 && d >= pd {
                                        self.send_speed = (d - pd) as f64 / dt;
                                        self.send_sample = Some((d, now));
                                    }
                                }
                                None => self.send_sample = Some((d, now)),
                            }
                            if self.settings.show_speed {
                                format!(
                                    "发送中 {:.1} / {:.1} MB · {:.1} MB/s",
                                    d as f64 / 1048576.0,
                                    t as f64 / 1048576.0,
                                    self.send_speed / 1048576.0
                                )
                            } else {
                                format!("发送中 {:.1} / {:.1} MB", d as f64 / 1048576.0, t as f64 / 1048576.0)
                            }
                        }
                        "sent" => {
                            if let Some((peer, files)) = self.pending_send.take() {
                                for f in files.into_iter().rev().take(20) {
                                    let p = std::path::PathBuf::from(&f);
                                    let name = p
                                        .file_name()
                                        .map(|n| n.to_string_lossy().to_string())
                                        .unwrap_or_else(|| f.clone());
                                    let folder = p
                                        .parent()
                                        .map(|d| d.to_string_lossy().to_string())
                                        .unwrap_or_default();
                                    self.history.insert(
                                        0,
                                        HistItem {
                                            name,
                                            folder,
                                            peer: peer.clone(),
                                            path: f,
                                            dir: 1,
                                        },
                                    );
                                }
                                if self.history.len() > 50 {
                                    self.history.truncate(50);
                                }
                            }
                            "已发送".into()
                        }
                        "declined" => "对方拒绝了".into(),
                        "failed" => format!("发送失败: {}", v["reason"].as_str().unwrap_or("")),
                        other => format!("发送: {other}"),
                    };
                }
                "log" => {
                    let msg = v["message"].as_str().unwrap_or("").trim().to_string();
                    if !msg.is_empty() {
                        let is_err = msg.contains("10048")
                            || msg.to_ascii_lowercase().contains("addrinuse")
                            || msg.to_ascii_lowercase().contains("address already in use")
                            || msg.starts_with("Error");
                        let shown: String = msg.chars().take(90).collect();
                        if tag == TAG_HW {
                            if is_err {
                                self.hw_status = if msg.contains("10048") || msg.to_ascii_lowercase().contains("addrinuse") {
                                    "端口 5684 被占用（NekoDrop 的华为分享还在运行）· 退出 NekoDrop 后会自动重试".into()
                                } else {
                                    format!("启动失败 · {shown}")
                                };
                            } else {
                                self.hw_status = "运行中（UDP 5684 / TCP 38791）".into();
                            }
                        } else if is_err {
                            self.mi_status = format!("启动失败 · {shown}");
                        } else {
                            self.mi_status = "运行中（mDNS Lyra）".into();
                        }
                    }
                }
                "mi_login_qr" => {
                    if v["gen"].as_u64() == Some(xiaomi_login::current_gen()) {
                        let path = v["path"].as_str().unwrap_or_default().to_string();
                        self.mi_error.clear();
                        self.mi_status = "等待手机扫码登录…".into();
                        if let Ok(bytes) = std::fs::read(&path) {
                            self.mi_qr = Some(std::sync::Arc::new(Image::from_bytes(
                                ImageFormat::Png,
                                bytes,
                            )));
                        }
                    }
                }
                "mi_login_ok" => {
                    if v["gen"].as_u64() == Some(xiaomi_login::current_gen()) {
                        let uid = v["uid"].as_str().unwrap_or_default().to_string();
                        self.mi_logging_in = false;
                        self.mi_qr = None;
                        self.mi_error.clear();
                        self.mi_status = "已登录".into();
                        self.notice = format!("小米账号登录成功（{uid}）");
                        if !self.settings.xiaomi {
                            self.settings.xiaomi = true;
                            save_settings(&self.settings);
                        }
                        self.start_xiaomi(cx);
                    }
                }
                "mi_login_err" => {
                    if v["gen"].as_u64() == Some(xiaomi_login::current_gen()) {
                        let msg = v["msg"].as_str().unwrap_or("未知错误").to_string();
                        self.mi_logging_in = false;
                        self.mi_qr = None;
                        self.mi_error = msg.clone();
                        self.mi_status = "未登录".into();
                        self.notice = format!("小米登录失败：{msg}");
                    }
                }
                _ => {}
            }
        }
        let mut dead = false;
        if let Some(c) = self.hw_child.as_mut() {
            if let Ok(Some(st)) = c.try_wait() {
                self.hw_child = None;
                self.hw_in = None;
                if self.settings.huawei && !self.hw_status.contains("端口 5684") && !self.hw_status.starts_with("启动失败") {
                    self.hw_status = format!("已退出 ({st})");
                }
                dead = true;
            }
        }
        if let Some(c) = self.mi_child.as_mut() {
            if let Ok(Some(st)) = c.try_wait() {
                self.mi_child = None;
                self.mi_in = None;
                if self.settings.xiaomi && !self.mi_status.starts_with("启动失败") {
                    self.mi_status = format!("已退出 ({st})");
                }
                dead = true;
            }
        }
        // 端口被占用 / 子进程意外退出时，每 5 秒自动重试一次（例如退出 NekoDrop 后自动恢复）
        let retry_due = |t: Option<std::time::Instant>| {
            t.is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(5))
        };
        if self.settings.huawei
            && self.hw_child.is_none()
            && self.hw_in.is_none()
            && retry_due(self.hw_last_try)
        {
            self.start_huawei(cx);
            dead = true;
        }
        if self.settings.xiaomi
            && !self.mi_logging_in
            && xiaomi_login::signed_in()
            && self.mi_child.is_none()
            && self.mi_in.is_none()
            && retry_due(self.mi_last_try)
        {
            self.start_xiaomi(cx);
            dead = true;
        }
        if dead {
            cx.notify();
        }
    }
}

impl Drop for NiuDrop {
    fn drop(&mut self) {
        self.stop_huawei();
        self.stop_xiaomi();
    }
}

// ---------- 小部件 ----------

fn icon(ch: &str, size: f32, color: u32) -> impl IntoElement {
    div()
        .text_size(px(size))
        .text_color(rgb(color))
        .child(SharedString::from(ch.to_string()))
}

fn rail_item(id: (&'static str, usize), svg_data: &'static str, active: bool, cx: &mut Context<NiuDrop>, page: Page) -> impl IntoElement {
    let base = div()
        .id(("rail", id.1))
        .w(px(40.))
        .h(px(40.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(10.))
        .cursor_pointer()
        .when(active, |d| d.bg(rgb(0xf0f0f2)))
        .hover(|d| d.bg(rgb(0xf5f5f7)));
    let fg = if active { FG } else { 0x8a8a92 };
    base.child(nav_svg(svg_data, 18., fg))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.page = page;
            cx.notify();
        }))
}

fn chip_button_icon(id: (&'static str, usize), data: &'static str, text: &str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(("chip", id.1))
        .h(px(30.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(4.))
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(0xdedee3))
        .bg(rgb(WHITE))
        .text_size(px(12.))
        .text_color(rgb(0x3a3a40))
        .cursor_pointer()
        .child(nav_svg(data, 13., 0x4a4a52))
        .child(SharedString::from(text.to_string()))
}

fn chip_button(id: (&'static str, usize), text: &str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(("chip", id.1))
        .h(px(30.))
        .px(px(12.))
        .flex()
        .items_center()
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(0xdedee3))
        .bg(rgb(WHITE))
        .text_size(px(12.5))
        .text_color(rgb(0x3a3a40))
        .cursor_pointer()
        .child(SharedString::from(text.to_string()))
}

fn ring(size_px: f32, color: u32, child: impl IntoElement) -> impl IntoElement {
    div()
        .w(px(size_px))
        .h(px(size_px))
        .rounded_full()
        .border_1()
        .border_color(rgb(color))
        .flex()
        .items_center()
        .justify_center()
        .child(child)
}

fn toggle_switch(on: bool) -> impl IntoElement {
    div()
        .w(px(40.))
        .h(px(22.))
        .rounded_full()
        .bg(rgb(if on { CHARCOAL } else { 0xd0d0d6 }))
        .flex()
        .items_center()
        .child(
            div()
                .w(px(16.))
                .h(px(16.))
                .rounded_full()
                .bg(rgb(WHITE))
                .ml(px(if on { 20. } else { 3. })),
        )
}

/// 分段控件（NekoDrop .nd-segment-box / .nd-segment）：选中淡灰底 + 深色强调文字，可带图标
fn segment(id: (&'static str, usize), text: &str, active: bool, icon: Option<(&'static str, u32)>) -> gpui::Stateful<gpui::Div> {
    let fg = if active { PRIMARY } else { 0x6b6b73 };
    let mut d = div()
        .id(id)
        .h(px(26.))
        .px(px(8.))
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .rounded(px(6.))
        .when(active, |d| d.bg(rgb(0xececee)))
        .text_size(px(12.))
        .text_color(rgb(fg))
        .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
        .cursor_pointer();
    if let Some((kind, color)) = icon {
        d = d.child(device_svg(kind, 13., if active { PRIMARY } else { color }));
    }
    d.child(SharedString::from(text.to_string()))
}

fn mb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1048576.0)
}

fn open_url(url: &str) {
    let _ = Command::new("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();
}

const LICENSE_TEXT: &str = include_str!("../LICENSE");
const THIRD_PARTY_TEXT: &str = include_str!("../THIRD-PARTY-NOTICES.txt");

/// 把许可文本写到配置目录（程序目录）并用记事本打开
fn show_license_file(name: &str, content: &str, notice: &mut String) {
    let dir = config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(name);
    match std::fs::write(&path, content) {
        Ok(()) => {
            let _ = Command::new("notepad.exe").arg(&path).spawn();
            *notice = format!("已打开 {name}：{}", path.display());
        }
        Err(e) => *notice = format!("写入 {name} 失败：{e}"),
    }
}

/// 读取 NekoDrop 共用的小米账号 ID（%LOCALAPPDATA%\nekodrop\xiaomi-account\credentials.json）
fn xiaomi_account_label() -> String {
    xiaomi_login::account_label()
}

/// 按 NekoDrop 规则：按扩展名归类到 程序/压缩包/文档/音乐/视频/图片/其他 子文件夹
fn received_category(name: &str) -> &'static str {
    let ext = std::path::Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "exe" | "msi" | "msix" | "apk" | "apks" | "xapk" | "hap" | "ipa" | "tipa" | "dmg"
        | "pkg" | "deb" => "程序",
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "tgz" | "iso" => "压缩包",
        "txt" | "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "md" | "rtf"
        | "csv" | "tsv" | "html" | "htm" | "epub" | "wps" | "et" | "dps" | "pages"
        | "numbers" | "odt" | "ods" | "odp" | "vcf" | "ics" | "notesairdropdocument" => "文档",
        "mp3" | "flac" | "wav" | "aac" | "m4a" | "opus" | "wma" | "amr" | "ogg" => "音乐",
        "mp4" | "mov" | "mkv" | "avi" | "webm" | "m4v" | "flv" | "wmv" | "mpeg" | "mpg"
        | "3gp" => "视频",
        "jpg" | "jpeg" | "png" | "gif" | "bmp" | "webp" | "heic" | "heif" | "avif" | "tiff"
        | "tif" | "dng" | "svg" | "ico" => "图片",
        _ => "其他",
    }
}

fn numbered_file_name(name: &str, suffix: &str) -> String {
    match name.rfind('.') {
        Some(dot) if dot > 0 => format!("{}{}{}", &name[..dot], suffix, &name[dot..]),
        _ => format!("{name}{suffix}"),
    }
}

/// 把刚收到的文件移动到类型子文件夹，返回 (原文件名, 最终完整路径)
fn organize_received(folder: &str, names: &[String]) -> Vec<(String, String)> {
    let root = std::path::Path::new(folder);
    let mut out = Vec::with_capacity(names.len());
    for name in names {
        let src = root.join(name);
        let fallback = || (name.clone(), src.to_string_lossy().to_string());
        if !src.is_file() {
            out.push(fallback());
            continue;
        }
        let cat_dir = root.join(received_category(name));
        if std::fs::create_dir_all(&cat_dir).is_err() {
            out.push(fallback());
            continue;
        }
        let mut moved = None;
        for n in 0..10_000usize {
            let suffix = if n == 0 {
                String::new()
            } else {
                format!(" ({n})")
            };
            let dest = cat_dir.join(numbered_file_name(name, &suffix));
            if dest.exists() {
                continue;
            }
            if std::fs::rename(&src, &dest).is_ok() {
                moved = Some(dest);
            }
            break;
        }
        match moved {
            Some(dest) => out.push((name.clone(), dest.to_string_lossy().to_string())),
            None => out.push(fallback()),
        }
    }
    out
}

impl NiuDrop {
    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_row()
            .items_center()
            .h(px(46.))
            .px(px(12.))
            .gap(px(8.))
            .border_b_1()
            .border_color(rgb(0xf3f3f5))
            .when(!self.rail_open, |d| {
                d.child(
                    div()
                        .id("rail-toggle")
                        .w(px(26.))
                        .h(px(26.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|d| d.bg(rgb(0xf0f0f2)))
                        .child(nav_svg(SVG_MENU, 17., 0x6f6f77))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.rail_open = true;
                            cx.notify();
                        })),
                )
            })
            .child(device_svg(
                host_kind(&self.settings.device_icon),
                16.,
                0x3a3a40,
            ))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(FG))
                    .child("NiuDrop"),
            )
            .child(div().w(px(6.)).h(px(6.)).rounded_full().bg(rgb(0x2f8f6b)))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_size(px(12.5))
                    .text_color(rgb(MUTED))
                    .child(format!(
                        "已就绪 · {} · {}",
                        self.settings.device_name,
                        self.ip.map(|i| i.to_string()).unwrap_or_else(|| "无网络".into())
                    )),
            )
            .child(div().flex_grow(1.).h(px(1.)))
            .child(
                div()
                    .id("win-close")
                    .cursor_pointer()
                    .on_click(cx.listener(|_this, _ev, _window, _cx| {
                        #[cfg(windows)]
                        tray::hide_main();
                    }))
                    .child(nav_svg(SVG_CLOSE, 13., 0x6f6f77)),
            )
    }

    fn rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(56.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(6.))
            .pb(px(10.))
            .gap(px(6.))
            .bg(rgb(WHITE))
            .border_r_1()
            .border_color(rgb(0xf3f3f5))
            .child(
                div()
                    .id("rail-toggle")
                    .w(px(40.))
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(0xf0f0f2)))
                    .child(nav_svg(SVG_MENU, 18., 0x6f6f77))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.rail_open = false;
                        cx.notify();
                    })),
            )
            .child(div().w(px(26.)).h(px(1.)).bg(rgb(0xe6e6ec)).my(px(2.)))
            .child(rail_item(("h", 0), SVG_HOME, self.page == Page::Home, cx, Page::Home))
            .child(rail_item(("t", 1), SVG_TRANSFER, self.page == Page::Transfer, cx, Page::Transfer))
            .child(rail_item(("g", 2), SVG_SETTINGS, self.page == Page::General, cx, Page::General))
            .child(div().flex_grow(1.).h(px(1.)))
            .child(div().w(px(26.)).h(px(1.)).bg(rgb(0xe6e6ec)).mb(px(2.)))
            .child(rail_item(("a", 3), SVG_INFO, self.page == Page::About, cx, Page::About))
    }

    fn home_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let peer_count = self.peers.len() + if self.demo_peer { 1 } else { 0 };
        let mut col = div()
            .id("home-scroll")
            .flex()
            .flex_col()
            .flex_grow(1.)
            .w_full()
            .min_w_0()
            .px(px(18.))
            .py(px(14.))
            .gap(px(12.))
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(7.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .child("附近的设备"),
                    )
                    .child(
                        div()
                            .px(px(6.))
                            .rounded(px(5.))
                            .bg(rgb(SOFT))
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(format!("{peer_count}")),
                    ),
            );

        // 雷达：同心圆 + 中央本机圆盘 + 环上设备节点（图标/名称/协议）
        let peers_snapshot = self.peers.clone();
        let host = host_kind(&self.settings.device_icon);
        let cy = 165.0_f32;
        let update_prompt = if self.update_dismissed {
            None
        } else {
            self.update_info.clone()
        };
        let y_off = if update_prompt.is_some() { 48.0 } else { 0.0 };
        let radar_h = 330.0 + y_off;
        let mut radar = div()
            .relative()
            .w_full()
            .h(px(radar_h))
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(WHITE))
            .child(
                div()
                    .absolute()
                    .left(px(0.))
                    .top(px(y_off))
                    .w_full()
                    .h(px(330.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                div()
                    .relative()
                    .w(px(240.))
                    .h(px(240.))
                    .child(ring(
                        240.,
                        0xeaeaee,
                        ring(
                            164.,
                            0xeaeaee,
                            // 本机圆盘（静止），雷达扫描扇形在其上层旋转
                            div()
                                .w(px(74.))
                                .h(px(74.))
                                .rounded_full()
                                .bg(rgb(0xf2f2f4))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .w(px(58.))
                                        .h(px(58.))
                                        .rounded_full()
                                        .bg(rgb(0xf7f7f8))
                                        .border_1()
                                        .border_color(rgb(PRIMARY))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(device_svg(host, 24., FG)),
                                ),
                        ),
                    ))
                    .child(
                        {
                            let start = RADAR_START.get_or_init(std::time::Instant::now);
                            let angle = (start.elapsed().as_secs_f32() / 3.0).fract()
                                * std::f32::consts::TAU;
                            div()
                                .absolute()
                                .left(px(0.))
                                .top(px(0.))
                                .w(px(240.))
                                .h(px(240.))
                                .child(
                                    svg()
                                        .data(SVG_RADAR_SWEEP.as_bytes())
                                        .size(px(240.))
                                        // SVG 必须有 text_color 才会被绘制，否则整张雷达扫描图不可见
                                        .text_color(rgb(0x2c2c33))
                                        .with_transformation(Transformation::rotate(radians(angle))),
                                )
                        },
                    ),
            )
            )
            .child(
                div()
                    .absolute()
                    .top(px(y_off + cy + 38.0))
                    .left(px(0.))
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(0x4a4a52))
                            .child("本机"),
                    ),
            );
        for (i, p) in peers_snapshot.iter().take(8).enumerate() {
            // 3×3 九宫格布局：中间是本机，周围 8 个位置按顺时针放设备，
            // 每个设备都有独立的图标+名称+协议区域，多设备时不会互相遮挡。
            const COLS: [f32; 3] = [62.0, 188.0, 314.0];
            const ROWS: [f32; 3] = [60.0, 165.0, 270.0];
            const SLOTS: [(usize, usize); 8] = [
                (1, 0), // 上
                (2, 0), // 右上
                (2, 1), // 右
                (2, 2), // 右下
                (1, 2), // 下
                (0, 2), // 左下
                (0, 1), // 左
                (0, 0), // 左上
            ];
            let (col, row) = SLOTS[i % 8];
            let px_c = COLS[col];
            let py_c = ROWS[row];
            let kind = peer_kind(p);
            let proto_label = if p.proto == "huawei" { "华为分享" } else { "小米互传" };
            let peer_id = p.id.clone();
            let peer_name = p.name.clone();
            let peer_id_2 = p.id.clone();
            let peer_name_2 = p.name.clone();
            let peer_id_3 = p.id.clone();
            let peer_name_3 = p.name.clone();
            let is_default = self.settings.default_devices.first().is_some_and(|x| x == &p.id);
            radar = radar
                .child(
                    div()
                        .id(("peer-disc", i))
                        .occlude()
                        .cursor_pointer()
                        .absolute()
                        .left(px(px_c - 25.0))
                        .top(px(y_off + py_c - 25.0))
                        .w(px(50.))
                        .h(px(50.))
                        .rounded_full()
                        .bg(rgb(WHITE))
                        .border_1()
                        .border_color(rgb(if is_default { PRIMARY } else { 0xdcdce2 }))
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|s| {
                            s.bg(rgb(0xf1f1f4))
                                .border_color(rgb(PRIMARY))
                                .shadow_md()
                        })
                        .child(device_svg(kind, 24., FG))
                        .when(is_default, |disc| {
                            disc.child(
                                div()
                                    .absolute()
                                    .top(px(2.))
                                    .right(px(2.))
                                    .w(px(16.))
                                    .h(px(16.))
                                    .rounded_full()
                                    .bg(rgb(PRIMARY))
                                    .border_1()
                                    .border_color(rgb(WHITE))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        div()
                                            .text_size(px(9.))
                                            .text_color(rgb(WHITE))
                                            .child("★"),
                                    ),
                            )
                        })
                        .on_mouse_down(gpui::MouseButton::Right, cx.listener({
                            let peer_id = peer_id.clone();
                            let peer_name = peer_name.clone();
                            move |this, _, _, cx| {
                                this.toggle_default_device(&peer_id, &peer_name, cx);
                            }
                        })),
                )
                .child(
                    div()
                        .id(("peer-name", i))
                        .occlude()
                        .cursor_pointer()
                        .absolute()
                        .left(px(px_c - 56.0))
                        .top(px(y_off + py_c + 28.0))
                        .w(px(112.))
                        .flex()
                        .justify_center()
                        .overflow_hidden()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(FG))
                                .whitespace_nowrap()
                                .truncate()
                                .child(p.name.clone()),
                        )
                        .on_mouse_down(gpui::MouseButton::Right, cx.listener({
                            let peer_id = peer_id_2.clone();
                            let peer_name = peer_name_2.clone();
                            move |this, _, _, cx| {
                                this.toggle_default_device(&peer_id, &peer_name, cx);
                            }
                        })),
                )
                .child(
                    div()
                        .id(("peer-proto", i))
                        .occlude()
                        .cursor_pointer()
                        .absolute()
                        .left(px(px_c - 56.0))
                        .top(px(y_off + py_c + 45.0))
                        .w(px(112.))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(rgb(MUTED))
                                .child(proto_label),
                        )
                        .on_mouse_down(gpui::MouseButton::Right, cx.listener({
                            let peer_id = peer_id_3.clone();
                            let peer_name = peer_name_3.clone();
                            move |this, _, _, cx| {
                                this.toggle_default_device(&peer_id, &peer_name, cx);
                            }
                        })),
                );
        }
        if peers_snapshot.is_empty() {
            radar = radar.child(
                div()
                    .absolute()
                    .top(px(y_off + 10.))
                    .left(px(0.))
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(MUTED))
                            .child("等待手机/平板出现… 打开系统分享即可"),
                    ),
            );
        }
        if let Some((tag, _url, pre)) = update_prompt {
            let tag_label = format!("发现新版本 {}{}", tag, if pre { "（预览版）" } else { "" });
            radar = radar
                .child(
                    div()
                        .absolute()
                        .top(px(47.))
                        .left(px(0.))
                        .w_full()
                        .h(px(1.))
                        .bg(rgb(0xededf0)),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(0.))
                        .left(px(0.))
                        .w_full()
                        .h(px(47.))
                        .px(px(14.))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_grow(1.)
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(FG))
                                        .whitespace_nowrap()
                                        .overflow_hidden()
                                        .child(tag_label),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(rgb(MUTED))
                                        .whitespace_nowrap()
                                        .child(format!(
                                            "蓝奏云下载 · 提取码 {LANZOU_CODE}"
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .id("radar-upd-now")
                                .cursor_pointer()
                                .flex_none()
                                .h(px(28.))
                                .px(px(16.))
                                .rounded(px(6.))
                                .bg(rgb(PRIMARY))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(WHITE))
                                        .child("更新"),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.update_dismissed = true;
                                    open_url(LANZOU_URL);
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("radar-upd-later")
                                .cursor_pointer()
                                .flex_none()
                                .h(px(28.))
                                .px(px(14.))
                                .rounded(px(6.))
                                .bg(rgb(WHITE))
                                .border_1()
                                .border_color(rgb(LINE))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .text_color(rgb(FG))
                                        .child("以后"),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.update_dismissed = true;
                                    cx.notify();
                                })),
                        ),
                );
        }
        col = col.child(radar);

        // 接收确认 / 进度
        if let Some(inc) = self.incoming.as_ref() {
            let sender = inc.sender.clone();
            let id = inc.id.clone();
            let proto = inc.proto;
            let show_speed = self.settings.show_speed;
            let (state, count, total, done) = (inc.state, inc.count, inc.total, inc.done);
            let speed = inc.speed;
            let mut card = div()
                .w_full()
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(LINE))
                .bg(rgb(WHITE))
                .px(px(14.))
                .py(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(FG))
                        .child(format!("{sender} 想要发送 {count} 个文件（{} MB）", mb(total))),
                );
            if state == 0 {
                card = card.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.))
                        .child(
                            div()
                                .id("accept")
                                .h(px(30.))
                                .px(px(14.))
                                .flex()
                                .items_center()
                                .rounded(px(8.))
                                .bg(rgb(PRIMARY))
                                .text_color(rgb(WHITE))
                                .text_size(px(12.5))
                                .cursor_pointer()
                                .child("接受")
                                .on_click(cx.listener({
                                    let id = id.clone();
                                    move |this, _, _, cx| {
                                        this.cmd_to(proto, json!({"do":"answer","id":id,"accept":true}));
                                        if let Some(i) = this.incoming.as_mut() {
                                            i.state = 1;
                                        }
                                        // 手动接受一次后，以后收到的分享直接自动接收，不再弹确认
                                        if this.settings.auto_accept != "all" {
                                            this.settings.auto_accept = "all".into();
                                            save_settings(&this.settings);
                                        }
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            div()
                                .id("decline")
                                .h(px(30.))
                                .px(px(14.))
                                .flex()
                                .items_center()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(rgb(0xdedee3))
                                .bg(rgb(WHITE))
                                .text_color(rgb(0x3a3a40))
                                .text_size(px(12.5))
                                .cursor_pointer()
                                .child("拒绝")
                                .on_click(cx.listener({
                                    let id = id.clone();
                                    move |this, _, _, cx| {
                                        this.cmd_to(proto, json!({"do":"answer","id":id,"accept":false}));
                                        this.incoming = None;
                                        cx.notify();
                                    }
                                })),
                        ),
                );
            } else {
                let pct = if total > 0 { done * 100 / total } else { 0 };
                let text = if show_speed && speed > 0.0 {
                    format!(
                        "传输中：{} MB / {} MB ({}%) · {:.1} MB/s",
                        mb(done),
                        mb(total),
                        pct,
                        speed / 1048576.0
                    )
                } else {
                    format!("传输中：{} MB / {} MB ({}%)", mb(done), mb(total), pct)
                };
                card = card.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(0x3a3a40))
                        .child(text),
                );
            }
            col = col.child(card);
        }

        // 拖放区：拖放文件到这里 / 或直接拖到上方设备 + 添加文件 + 粘贴
        let drop = div()
            .id("dropzone")
            .w_full()
            .rounded(px(12.))
            .border_1()
            .border_dashed()
            .border_color(rgb(0xd9d9df))
            .bg(rgb(WHITE))
            .px(px(10.))
            .py(px(9.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(9.))
            .child(
                div()
                    .w(px(34.))
                    .h(px(34.))
                    .flex_none()
                    .rounded_full()
                    .bg(rgb(SOFT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(nav_svg(SVG_RECEIVED, 16., 0x4a4a52)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_grow(1.)
                    .min_w_0()
                    .gap(px(1.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(FG))
                            .child("拖放文件到这里"),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(MUTED))
                            .child("或直接拖到上方设备"),
                    ),
            )
            .child(
                chip_button_icon(("addfiles", 1), SVG_ADD, "添加文件").on_click(cx.listener(
                    |this, _, _, cx| {
                        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
                            files: true,
                            directories: false,
                            multiple: true,
                            prompt: None,
                        });
                        cx.spawn(async move |weak, cx| {
                            if let Ok(Ok(Some(paths))) = rx.await {
                                let files: Vec<String> = paths
                                    .iter()
                                    .map(|p| p.to_string_lossy().to_string())
                                    .collect();
                                let _ = weak.update(cx, |app, cx| app.send_dropped_files(files, cx));
                            }
                        })
                        .detach();
                        let _ = this;
                    },
                )),
            )
            .child(
                chip_button_icon(("paste", 2), SVG_PASTE, "粘贴").on_click(cx.listener(|this, _, _, cx| {
                    let mut files: Vec<String> = Vec::new();
                    if let Some(item) = cx.read_from_clipboard() {
                        for e in item.entries {
                            match e {
                                gpui::ClipboardEntry::ExternalPaths(p) => {
                                    for path in p.paths() {
                                        files.push(path.to_string_lossy().to_string());
                                    }
                                }
                                gpui::ClipboardEntry::String(s) => {
                                    for line in s.text.lines() {
                                        let t = line.trim().trim_matches('"');
                                        if !t.is_empty() && std::path::Path::new(t).exists() {
                                            files.push(t.to_string());
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    if files.is_empty() {
                        this.notice = "剪贴板里没有可发送的文件".into();
                        cx.notify();
                    } else {
                        this.send_dropped_files(files, cx);
                    }
                })),
            )
            .on_drop(cx.listener(|this, drop: &ExternalPaths, _, cx| {
                let files: Vec<String> = drop
                    .paths()
                    .iter()
                    .map(|p| p.to_string_lossy().to_string())
                    .collect();
                this.send_dropped_files(files, cx);
            }));
        col = col.child(drop);

        if !self.notice.is_empty() {
            col = col.child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(0x3a3a40))
                    .child(self.notice.clone()),
            );
        }

        // 最近收到 / 最近发送 + 全部历史
        let tab = self.hist_tab;
        let show_all = self.show_all_history;
        let tabs_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .w_full()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(2.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(0xdedee3))
                    .bg(rgb(WHITE))
                    .p(px(2.))
                    .child(
                        segment(("ht", 0), "最近收到", tab == 0, None).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.hist_tab = 0;
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        segment(("ht", 1), "最近发送", tab == 1, None).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.hist_tab = 1;
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(div().flex_grow(1.).h(px(1.)))
            .child(
                chip_button(("allhist", 1), if show_all { "收起历史" } else { "全部历史" }).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.show_all_history = !this.show_all_history;
                        cx.notify();
                    }),
                ),
            );
        col = col.child(tabs_row);

        let items: Vec<HistItem> = self
            .history
            .iter()
            .filter(|h| h.dir == tab)
            .cloned()
            .collect();
        if items.is_empty() {
            col = col.child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(0xa0a0a8))
                    .child(if tab == 0 { "还没有收到文件" } else { "还没有发送记录" }),
            );
        } else {
            let limit = if show_all { 50 } else { 3 };
            for (i, h) in items.iter().take(limit).enumerate() {
                let path = h.path.clone();
                let folder = h.folder.clone();
                let path_copy = path.clone();
                let is_recv = h.dir == 0;
                let mut row = div()
                    .id(("hist", i))
                    .w_full()
                    .min_w_0()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(WHITE))
                    .px(px(10.))
                    .py(px(8.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(nav_svg(if is_recv { SVG_RECEIVED } else { SVG_SENT }, 14., 0x5a5a62))
                    .child(
                        div()
                            .flex_grow(1.)
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(rgb(0x2c2c33))
                            .child(format!("{} · {}", h.peer, h.name)),
                    )
                    .child(
                        div()
                            .id(("histcopy", i))
                            .w(px(26.))
                            .h(px(24.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgb(0xdedee3))
                            .bg(rgb(WHITE))
                            .cursor_pointer()
                            .child(nav_svg(SVG_COPY, 14., 0x4a4a52))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    path_copy.clone(),
                                ));
                                this.notice = "已复制文件路径".into();
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id(("histopen", i))
                            .h(px(26.))
                            .px(px(10.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .rounded(px(7.))
                            .border_1()
                            .border_color(rgb(0xdedee3))
                            .bg(rgb(WHITE))
                            .text_size(px(11.5))
                            .text_color(rgb(0x3a3a40))
                            .cursor_pointer()
                            .child("打开")
                            .on_click(cx.listener(move |_, _, _, _| {
                                if std::path::Path::new(&path).exists() {
                                    let _ = Command::new("explorer.exe")
                                        .arg(format!("/select,{}", path))
                                        .spawn();
                                } else {
                                    let _ = Command::new("explorer.exe").arg(&folder).spawn();
                                }
                            })),
                    );
                if is_recv {
                    let _ = &mut row;
                }
                col = col.child(row);
            }
        }
        col
    }

    fn transfer_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let hw_on = self.settings.huawei;
        let mi_on = self.settings.xiaomi;
        let hw_status = self.hw_status.clone();
        let mi_status = self.mi_status.clone();
        let ip = self.ip.map(|i| i.to_string()).unwrap_or_else(|| "无".into());
        let mi_account = xiaomi_account_label();
        let mi_signed = xiaomi_login::signed_in();
        let mi_logging = self.mi_logging_in;
        let mi_qr = self.mi_qr.clone();
        let mi_error = self.mi_error.clone();
        let auto_accept = self.settings.auto_accept.clone();
        let copy_received_text = self.settings.copy_received_text;
        let keep_file_time = self.settings.keep_file_time;
                let mut col = div()
            .id("transfer-scroll")
            .flex()
            .flex_col()
            .flex_grow(1.)
            .w_full()
            .min_w_0()
            .px(px(18.))
            .py(px(14.))
            .gap(px(12.))
            .overflow_y_scroll()
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("互传"),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(MUTED))
                    .child(format!("本机局域网地址 {ip} · 移动端无需装 App，走系统原生分享")),
            )
            // 华为分享
            .child(
                div()
                    .w_full()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(WHITE))
                    .px(px(14.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .child(
                                div()
                                    .flex_grow(1.)
                                    .min_w_0()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .whitespace_nowrap()
                                    .child("华为分享"),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .pr(px(8.))
                                    .text_size(px(11.))
                                    .text_color(rgb(0x6b6b73))
                                    .whitespace_nowrap()
                                    .child(hw_status),
                            )
                            .child(
                                div()
                                    .id("sw-huawei")
                                    .cursor_pointer()
                                    .child(toggle_switch(hw_on))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings.huawei = !this.settings.huawei;
                                        this.apply_transfer_switches(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(MUTED))
                            .child("同一局域网；首次在华为分享里设为“所有人可见”"),
                    ),
            )
            // 小米澎湃OS互联
            .child(
                div()
                    .w_full()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(WHITE))
                    .px(px(14.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .child(
                                div()
                                    .flex_grow(1.)
                                    .min_w_0()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .whitespace_nowrap()
                                    .child("小米澎湃 OS 互联"),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .pr(px(8.))
                                    .text_size(px(11.))
                                    .text_color(rgb(0x6b6b73))
                                    .whitespace_nowrap()
                                    .child(mi_status),
                            )
                            .child(
                                div()
                                    .id("sw-xiaomi")
                                    .cursor_pointer()
                                    .child(toggle_switch(mi_on))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings.xiaomi = !this.settings.xiaomi;
                                        this.apply_transfer_switches(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(MUTED))
                            .child("文件管理 → 发送 → 我的笔记本"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(if mi_signed { rgb(0x2f8f6b) } else if mi_logging { rgb(0x2a8a8a) } else { rgb(0x6b6b73) })
                            .child(if mi_signed {
                                format!("已登录 · 小米账号 {mi_account}")
                            } else if mi_logging {
                                "等待扫码登录…".to_string()
                            } else {
                                "未登录。小米互传第一次发送时会要求扫码登录，也可以在这里先登录。".to_string()
                            }),
                    )
                    .child(
                        if mi_signed {
                            chip_button(("mi-logout", 1), "退出登录").self_start().on_click(cx.listener(
                                |this, _, _, cx| {
                                    xiaomi_login::cancel_login();
                                    this.stop_xiaomi();
                                    match xiaomi_login::logout() {
                                        Ok(()) => {
                                            this.mi_logging_in = false;
                                            this.mi_qr = None;
                                            this.mi_error.clear();
                                            this.mi_status = "未登录".into();
                                            this.notice = "已退出小米账号".into();
                                        }
                                        Err(e) => {
                                            this.notice = format!("退出登录失败：{e}");
                                        }
                                    }
                                    cx.notify();
                                },
                            ))
                        } else if mi_logging {
                            chip_button(("mi-login", 2), "取消扫码").on_click(cx.listener(
                                |this, _, _, cx| {
                                    xiaomi_login::cancel_login();
                                    this.mi_logging_in = false;
                                    this.mi_qr = None;
                                    this.mi_error.clear();
                                    this.mi_status = "未登录".into();
                                    cx.notify();
                                },
                            ))
                        } else {
                            div()
                                .id("mi-login")
                                .h(px(30.))
                                .px(px(16.))
                                .flex()
                                .items_center()
                                .rounded(px(8.))
                                .bg(rgb(0x2c2c33))
                                .text_color(rgb(WHITE))
                                .text_size(px(12.5))
                                .cursor_pointer()
                                .child("扫码登录")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.mi_logging_in = true;
                                    this.mi_qr = None;
                                    this.mi_error.clear();
                                    this.mi_status = "正在获取登录二维码…".into();
                                    this.notice = "正在向小米请求登录二维码…".into();
                                    xiaomi_login::spawn_login(this.tx.clone());
                                    cx.notify();
                                }))
                        },
                    )
                    .when(!mi_error.is_empty(), |card| {
                        card.child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(0xc03b3b))
                                .child(mi_error.clone()),
                        )
                    })
                    .when(mi_qr.is_some(), |card| {
                        let qr = mi_qr.clone().unwrap();
                        card.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(12.))
                                .pt(px(2.))
                                .child(
                                    div()
                                        .w(px(180.))
                                        .h(px(180.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(rgb(LINE))
                                        .bg(rgb(WHITE))
                                        .overflow_hidden()
                                        .child(img(qr).w_full().h_full()),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .flex_grow(1.)
                                        .min_w_0()
                                        .gap(px(4.))
                                        .text_size(px(11.5))
                                        .text_color(rgb(MUTED))
                                        .child("请使用小米手机或平板，打开小米账号后扫码登录。")
                                        .child("扫码成功后会自动完成设备证书注册。"),
                                ),
                        )
                    }),
            );

        // 自动接收
        let mut auto_seg = div()
            .flex()
            .flex_row()
            .gap(px(2.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(0xdedee3))
            .bg(rgb(0xfafafb))
            .p(px(2.));
        for (i, (key, label)) in [("off", "关闭"), ("contacts", "仅限联系人"), ("all", "全部")]
            .into_iter()
            .enumerate()
        {
            let active = auto_accept == key;
            auto_seg = auto_seg.child(segment(("ca", i), label, active, None).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.settings.auto_accept = key.to_string();
                    save_settings(&this.settings);
                    cx.notify();
                },
            )));
        }
        col = col.child(
            div()
                .w_full()
                .min_w_0()
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(LINE))
                .bg(rgb(WHITE))
                .px(px(14.))
                .py(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_grow(1.)
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(FG))
                                .child("自动接收"),
                        )
                        .child(auto_seg),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(px(11.5))
                        .text_color(rgb(MUTED))
                        .child("关闭时逐次询问。“仅限联系人”包括自己的设备，需先登录或导入证书。“全部”会直接接收任何人发来的文件和链接。"),
                ),
        );

        // 收到文件后
        fn after_row(
            id: &'static str,
            title: &'static str,
            desc: &'static str,
            on: bool,
        ) -> gpui::Stateful<gpui::Div> {
            div()
                .id(id)
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .cursor_pointer()
                .child(
                    div()
                        .flex_grow(1.)
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(FG))
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(MUTED))
                                .child(desc),
                        ),
                )
                .child(toggle_switch(on))
        }
        let copy_text_row = after_row(
            "after-copy-text",
            "自动复制收到的文本",
            "纯文本或备忘录会覆盖剪贴板中的内容。",
            copy_received_text,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.settings.copy_received_text = !this.settings.copy_received_text;
            save_settings(&this.settings);
            cx.notify();
        }));
        let keep_time_row = after_row(
            "after-keep-time",
            "保留文件时间",
            "收发时保留创建、修改和访问时间。只有一个时间时，三项都用它。",
            keep_file_time,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.settings.keep_file_time = !this.settings.keep_file_time;
            save_settings(&this.settings);
            cx.notify();
        }));
        col = col.child(
            div()
                .w_full()
                .min_w_0()
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(LINE))
                .bg(rgb(WHITE))
                .px(px(14.))
                .py(px(12.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(FG))
                        .child("收到文件后"),
                )
                .child(copy_text_row)
                .child(keep_time_row),
        );
        col
    }

    fn general_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let icon_choice = self.settings.device_icon.clone();
        let drag_float = self.settings.drag_float;
        let edge_now = self.settings.dock_edge.clone();
                let defaults = self.settings.default_devices.clone();
        let folder_display = self.folder_edit.read(cx).text.clone();
        let sort_on = self.settings.sort_files;

        // 可添加的默认发送设备：已发现且尚未加入默认列表的
        let available: Vec<(String, String)> = self
            .peers
            .iter()
            .filter(|p| !defaults.contains(&p.id))
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect();
        let avail_ids: Vec<String> = available.iter().map(|(id, _)| id.clone()).collect();
        let selected_id = self
            .selected_default
            .clone()
            .filter(|id| avail_ids.contains(id))
            .or_else(|| avail_ids.first().cloned());
        let selected_label = selected_id
            .as_ref()
            .and_then(|id| available.iter().find(|(pid, _)| pid == id))
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| "附近暂无可选设备".to_string());
        let selected_for_add = selected_id.clone();

        let show_saved = self
            .saved_at
            .map(|t| t.elapsed() < Duration::from_secs(3))
            .unwrap_or(false);
        let mut col = div()
            .id("general-scroll")
            .flex()
            .flex_col()
            .flex_grow(1.)
            .w_full()
            .min_w_0()
            .px(px(18.))
            .py(px(14.))
            .gap(px(12.))
            .overflow_y_scroll()
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("常规"),
            )
            .child(
                div()
                    .w_full()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .px(px(14.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(0x3a3a40))
                                    .child("本机名称（显示在对方列表里）"),
                            )
                            .when(show_saved, |row| {
                                row.child(
                                    div()
                                        .flex_none()
                                        .text_size(px(12.))
                                        .text_color(rgb(0x2f8f6b))
                                        .child("已保存"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_grow(1.)
                                    .min_w_0()
                                    .h(px(34.))
                                    .child(self.name_edit.clone()),
                            )
                            .child(
                                div()
                                    .id("save-settings")
                                    .flex_none()
                                    .h(px(34.))
                                    .px(px(14.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(8.))
                                    .bg(rgb(PRIMARY))
                                    .hover(|s| s.bg(rgb(0x44444c)))
                                    .active(|s| s.bg(rgb(0x1c1c21)))
                                    .text_color(rgb(WHITE))
                                    .text_size(px(12.5))
                                    .cursor_pointer()
                                    .child("保存")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let name = this.name_edit.read(cx).text.trim().to_string();
                                        let folder = this.folder_edit.read(cx).text.trim().to_string();
                                        if !name.is_empty() {
                                            this.settings.device_name = name;
                                        }
                                        if !folder.is_empty() {
                                            this.settings.folder = folder;
                                        }
                                        save_settings(&this.settings);
                                        this.stop_huawei();
                                        this.stop_xiaomi();
                                        this.hw_child = None;
                                        this.mi_child = None;
                                        this.apply_transfer_switches(cx);
                                        this.saved_at = Some(std::time::Instant::now());
                                        this.notice = "设置已保存".into();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .border_t_1()
                            .border_color(rgb(0xf0f0f2)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .w_full()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_grow(1.)
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(FG))
                                            .child("接收文件夹"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(MUTED))
                                            .overflow_hidden()
                                            .truncate()
                                            .child(folder_display),
                                    ),
                            )
                            .child(
                                chip_button(("openfolder", 1), "打开文件夹").on_click(cx.listener(
                                    |this, _, _, _| {
                                        let _ = std::fs::create_dir_all(&this.settings.folder);
                                        let _ = Command::new("explorer.exe")
                                            .arg(&this.settings.folder)
                                            .spawn();
                                    },
                                )),
                            )
                            .child(
                                chip_button(("browsefolder", 2), "更改...")
                                    .hover(|s| s.bg(rgb(0xf0f0f2)))
                                    .active(|s| s.bg(rgb(0xe2e2e6)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        #[cfg(windows)]
                                        {
                                            tray::set_dialog_open(true);
                                            pick_folder_async(tray::main_hwnd(), this.tx.clone());
                                        }
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .w_full()
                            .child(
                                div()
                                    .flex_grow(1.)
                                    .text_size(px(12.5))
                                    .text_color(rgb(0x3a3a40))
                                    .child("按文件类型分类"),
                            )
                            .child(
                                div()
                                    .id("sw-sort")
                                    .cursor_pointer()
                                    .child(toggle_switch(sort_on))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings.sort_files = !this.settings.sort_files;
                                        save_settings(&this.settings);
                                        cx.notify();
                                    })),
                            ),
                    ),
            );

        // 本机图标：自动 / 台式机 / 笔记本
        let mut seg = div()
            .flex()
            .flex_row()
            .gap(px(2.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(0xdedee3))
            .bg(rgb(WHITE))
            .p(px(2.));
        for (i, (key, label, ic)) in [
            ("auto", "自动", None),
            ("desktop", "台式机", Some(("desktop", 0x6b6b73))),
            ("laptop", "笔记本", Some(("laptop", 0x6b6b73))),
        ]
        .into_iter()
        .enumerate()
        {
            let active = icon_choice == key;
            seg = seg.child(segment(("ci", i), label, active, ic).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.settings.device_icon = key.to_string();
                    save_settings(&this.settings);
                    cx.notify();
                },
            )));
        }
        col = col.child(
            div()
                .w_full()
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(LINE))
                .px(px(14.))
                .py(px(12.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(FG))
                        .child("本机图标"),
                )
                .child(div().flex_grow(1.).h(px(1.)))
                .child(seg),
        );

        // 拖动文件时显示悬浮窗 + 默认停靠位置
        let mut float_col = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_grow(1.)
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(FG))
                                    .child("拖动文件时显示悬浮窗"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(MUTED))
                                    .w_full()
                                    .child("把文件或链接拖到屏幕边缘，可同时发给多台设备。"),
                            ),
                    )
                    .child(
                        div()
                            .id("tg-float")
                            .cursor_pointer()
                            .child(toggle_switch(drag_float))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.drag_float = !this.settings.drag_float;
                                save_settings(&this.settings);
                                cx.notify();
                            })),
                    ),
            );
        if drag_float {
            let mut edges = div()
                .flex()
                .flex_row()
                .gap(px(2.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(0xdedee3))
                .bg(rgb(0xfafafb))
                .p(px(2.));
            for (i, (side, label)) in [("right", "右侧"), ("left", "左侧"), ("top", "顶部"), ("bottom", "底部")]
                .into_iter()
                .enumerate()
            {
                let active = edge_now == side;
                edges = edges.child(segment(("ce", i), label, active, None).on_click(cx.listener(
                    move |this, _, _window, cx| {
                        this.settings.dock_edge = side.to_string();
                        save_settings(&this.settings);
                        cx.notify();
                    },
                )));
            }
            float_col = float_col.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_grow(1.)
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(0x3a3a40))
                                    .child("默认停靠位置"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(MUTED))
                                    .w_full()
                                    .child("拖动悬浮窗后会记住新位置。"),
                            ),
                    )
                    .child(edges),
            );
        }
        col = col.child(
            div()
                .w_full()
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(LINE))
                .px(px(14.))
                .py(px(12.))
                .child(float_col),
        );

        // 默认发送设备
        let default_id = defaults.first().cloned();
        let default_peer = default_id.as_ref().and_then(|id| {
            self.peers.iter().find(|p| &p.id == id).map(|p| {
                (
                    p.name.clone(),
                    if p.proto == "huawei" { "华为分享" } else { "小米互传" },
                )
            })
        });
        let avail_for_select = avail_ids.clone();
        let sel_now = selected_id.clone();
        let mut dev_card = div()
            .w_full()
            .min_w_0()
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(LINE))
            .px(px(14.))
            .py(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(FG))
                    .child("默认发送设备"),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(MUTED))
                    .w_full()
                    .child("拖到悬浮窗时自动发给默认设备；在首页右键设备也可以快速切换。"),
            );
        if let Some(id) = default_id.clone() {
            let (name, proto_label) = match &default_peer {
                Some((n, pr)) => (n.clone(), pr.to_string()),
                None if id.starts_with("hw:") => ("华为设备（当前离线）".to_string(), String::new()),
                None if id.starts_with("mlx:") => ("小米设备（当前离线）".to_string(), String::new()),
                None => ("默认设备（当前离线）".to_string(), String::new()),
            };
            let rm = id.clone();
            dev_card = dev_card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(8.))
                    .bg(rgb(SOFT))
                    .border_1()
                    .border_color(rgb(0xe8e8ec))
                    .child(
                        div()
                            .flex_none()
                            .w(px(24.))
                            .h(px(24.))
                            .rounded_full()
                            .bg(rgb(PRIMARY))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(WHITE))
                                    .child("★"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_grow(1.)
                            .min_w_0()
                            .gap(px(1.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(FG))
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(name),
                            )
                            .when(!proto_label.is_empty(), |c| {
                                c.child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(rgb(MUTED))
                                        .child(proto_label),
                                )
                            }),
                    )
                    .child(
                        chip_button(("def-rm", 1), "取消").on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.settings.default_devices.retain(|x| x != &rm);
                                save_settings(&this.settings);
                                cx.notify();
                            },
                        )),
                    ),
            );
        } else {
            dev_card = dev_card.child(
                div()
                    .w_full()
                    .h(px(40.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(0xe5e5ea))
                    .text_size(px(11.5))
                    .text_color(rgb(MUTED))
                    .child("未设置默认设备"),
            );
        }
        let has_avail = !avail_ids.is_empty();
        let mut select_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .w_full()
            .child(
                div()
                    .id("def-select")
                    .flex_grow(1.)
                    .min_w_0()
                    .h(px(34.))
                    .px(px(10.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(0xdedee3))
                    .bg(rgb(WHITE))
                    .text_size(px(12.))
                    .text_color(rgb(if has_avail { 0x3a3a40 } else { 0xa0a0a8 }))
                    .when(has_avail, |d| d.cursor_pointer())
                    .child(
                        div()
                            .flex_grow(1.)
                            .min_w_0()
                            .whitespace_nowrap()
                            .truncate()
                            .child(selected_label),
                    )
                    .when(has_avail, |d| {
                        d.child(div().flex_none().text_size(px(10.)).text_color(rgb(MUTED)).child("▾"))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if avail_for_select.is_empty() {
                            return;
                        }
                        let cur = this.selected_default.clone().or_else(|| sel_now.clone());
                        let next = match cur
                            .and_then(|c| avail_for_select.iter().position(|x| x == &c))
                        {
                            Some(i) => avail_for_select[(i + 1) % avail_for_select.len()].clone(),
                            None => avail_for_select[0].clone(),
                        };
                        this.selected_default = Some(next);
                        cx.notify();
                    })),
            );
        if has_avail {
            select_row = select_row.child(
                chip_button(("def-add", 1), "设为默认").on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(id) = selected_for_add.clone() {
                            this.settings.default_devices = vec![id];
                            this.selected_default = None;
                            save_settings(&this.settings);
                            cx.notify();
                        }
                    },
                )),
            );
        }
        dev_card = dev_card.child(select_row);
        col = col.child(dev_card);
        col
    }

    fn about_page(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let about_msg = self.about_update_msg.clone();
        let has_new_update = self.update_info.as_ref().is_some_and(|(tag, _, _)| {
            version_gt(tag.trim_start_matches(['v', 'V']), env!("CARGO_PKG_VERSION"))
        });
        div()
            .id("about-scroll")
            .flex()
            .flex_col()
            .flex_grow(1.)
            .w_full()
            .min_w_0()
            .px(px(18.))
            .py(px(14.))
            .gap(px(10.))
            .overflow_y_scroll()
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("关于"),
            )
            // 版本卡
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(WHITE))
                    .px(px(14.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .w(px(42.))
                                    .h(px(42.))
                                    .rounded(px(11.))
                                    .bg(rgb(0x2c2c33))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(nav_svg(SVG_NIU_LOGO, 30., 0xffffff)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_grow(1.)
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .text_size(px(15.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("NiuDrop"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .text_color(rgb(MUTED))
                                                    .child("牛投"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(rgb(MUTED))
                                                    .child(env!("CARGO_PKG_VERSION")),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("btn-update")
                                            .self_start()
                                            .h(px(28.))
                                            .px(px(14.))
                                            .mt(px(4.))
                                            .flex()
                                            .items_center()
                                            .rounded(px(8.))
                                            .bg(rgb(0x2c2c33))
                                            .text_color(rgb(WHITE))
                                            .text_size(px(12.5))
                                            .cursor_pointer()
                                            .child("检查更新")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.notice = "正在检查更新…".into();
                                                this.about_update_msg = "正在检查更新…".into();
                                                spawn_update_check(this.tx.clone(), true);
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .when(!about_msg.is_empty(), |card| {
                        let mut block = div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(0x2f8f6b))
                                    .child(about_msg),
                            );
                        if has_new_update {
                            block = block.child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(5.))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(MUTED))
                                            .child("蓝奏云："),
                                    )
                                    .child(
                                        div()
                                            .id("about-lanzou-link")
                                            .cursor_pointer()
                                            .text_size(px(11.5))
                                            .text_color(rgb(0x1a73e8))
                                            .child(LANZOU_URL)
                                            .on_click(cx.listener(|_, _, _, _| {
                                                open_url(LANZOU_URL);
                                            })),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(MUTED))
                                            .child(format!("提取码：{LANZOU_CODE}")),
                                    ),
                            );
                        }
                        card.child(block)
                    })
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(MUTED))
                            .w_full()
                            .child("只做小米手机 / 华为平板 ↔ 电脑互传的轻量 Windows 客户端"),
                    ),
            )
            // 项目链接
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(WHITE))
                    .px(px(14.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(FG))
                            .child("NiuDrop 官网 · GitHub 仓库"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(6.))
                            .child(
                                chip_button(("lk1", 1), "官网").on_click(cx.listener(|_, _, _, _| {
                                    open_url("https://niudrop.9niu.top");
                                })),
                            )
                            .child(
                                chip_button(("lk2", 2), "GitHub 仓库").on_click(cx.listener(
                                    |_, _, _, _| {
                                        open_url("https://github.com/niustark/Niudrop");
                                    },
                                )),
                            )
                            .child(
                                chip_button(("lk4", 4), "发行版").on_click(cx.listener(
                                    |_, _, _, _| {
                                        open_url("https://github.com/niustark/Niudrop/releases");
                                    },
                                )),
                            ),
                    ),
            )
            // 开源与许可
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(FG))
                    .child("开源与许可"),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(WHITE))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .px(px(14.))
                            .py(px(12.))
                            .border_b_1()
                            .border_color(rgb(0xf3f3f5))
                            .child(icon("▤", 14., 0x5a5a62))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_grow(1.)
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(FG))
                                            .child("许可证"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(MUTED))
                                            .w_full()
                                            .child("遵循 GNU Affero 通用公共许可证第 3 版 (AGPL-3.0)。"),
                                    ),
                            )
                            .child(
                                chip_button(("btn-license", 1), "查看许可证").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        let mut notice = String::new();
                                        show_license_file("LICENSE-AGPL-3.0.txt", LICENSE_TEXT, &mut notice);
                                        this.notice = notice;
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .px(px(14.))
                            .py(px(12.))
                            .child(icon("◈", 14., 0x5a5a62))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_grow(1.)
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(FG))
                                            .child("第三方组件"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(MUTED))
                                            .w_full()
                                            .child("开源组件、许可声明与贡献者名单。"),
                                    ),
                            )
                            .child(
                                chip_button(("btn-third", 2), "查看许可声明").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        let mut notice = String::new();
                                        show_license_file(
                                            "THIRD-PARTY-NOTICES.txt",
                                            THIRD_PARTY_TEXT,
                                            &mut notice,
                                        );
                                        this.notice = notice;
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(MUTED))
                    .w_full()
                    .child("协议实现参考 NekoDrop（GPL-2.0 / 华为分享部分 GPL-3.0，来自 anDrop）。移动端不装 App：小米走系统互传 / 小米分享，华为走华为分享。"),
            )
    }
}

impl Render for NiuDrop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 首帧时窗口已真正创建，用 Win32 物理像素固定停靠到工作区右下角
        if !self.docked {
            self.docked = true;
            dock_edge(window, "right");
        }
        let content: gpui::AnyElement = match self.page {
            Page::Home => self.home_page(cx).into_any_element(),
            Page::Transfer => self.transfer_page(cx).into_any_element(),
            Page::General => self.general_page(cx).into_any_element(),
            Page::About => self.about_page(cx).into_any_element(),
        };
        let main_col = div()
            .flex()
            .flex_col()
            .flex_grow(1.)
            .min_w_0()
            .h_full()
            .child(self.header(cx));
        div()
            .flex()
            .flex_row()
            .size_full()
            .bg(rgb(WHITE))
            .text_color(rgb(FG))
            .font_family("Microsoft YaHei UI")
            .when(self.rail_open, |d| d.child(self.rail(cx)))
            .child(main_col.child(content))
    }
}

/// 仿 NekoDrop 主面板：468×700 逻辑像素，固定停靠在工作区右下角，距边缘 12 逻辑像素。
/// 用 Win32 物理像素定位，避免 gpui 与 Windows DPI 虚拟化的坐标系不一致。
#[cfg(windows)]
fn dock_edge(window: &Window, _edge: &str) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, SystemParametersInfoW,
    };
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(h) = handle.as_raw() else {
        return;
    };
    let hwnd = h.hwnd.get() as *mut core::ffi::c_void;
    let mut dx = 96u32;
    let mut dy = 96u32;
    let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let dpi_res = unsafe { GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) };
    let scale = if dpi_res == 0 && dx >= 96 { dx as f32 / 96.0 } else { 1.0 };
    let mut work = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            &mut work as *mut _ as *mut core::ffi::c_void,
            0,
        )
    };
    if ok == 0 || work.right <= work.left || work.bottom <= work.top {
        return;
    }
    // 目标尺寸与边距都用物理像素计算（scale 来自显示器真实 DPI）
    let (w, h, gap) = (468.0f32, 700.0f32, 12.0f32);
    let gap_px = (gap * scale).round() as i32;
    let width_px = ((w * scale).round() as i32).min(work.right - work.left - gap_px * 2);
    let height_px = ((h * scale).round() as i32).min(work.bottom - work.top - gap_px * 2);
    let left_px = work.right - gap_px - width_px;
    let top_px = work.bottom - gap_px - height_px;
    // 进程已是 Per-Monitor V2 DPI 感知，Win32 坐标就是物理像素，直接设置
    unsafe {
        SetWindowPos(
            hwnd,
            core::ptr::null_mut(),
            left_px,
            top_px,
            width_px,
            height_px,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

#[cfg(not(windows))]
fn dock_edge(_window: &Window, _edge: &str) {}

/// 比较版本号 a 是否大于 b（取前三段数字，忽略 v 前缀和预发布后缀）
fn version_gt(a: &str, b: &str) -> bool {
    let parse = |s: &str| -> Vec<u32> {
        s.split(|c: char| !c.is_ascii_digit())
            .filter(|x| !x.is_empty())
            .take(3)
            .map(|x| x.parse().unwrap_or(0))
            .collect()
    };
    let (pa, pb) = (parse(a), parse(b));
    for i in 0..3 {
        let x = *pa.get(i).unwrap_or(&0);
        let y = *pb.get(i).unwrap_or(&0);
        if x != y {
            return x > y;
        }
    }
    false
}

fn spawn_update_check(tx: Sender<(u8, Value)>, manual: bool) {
    std::thread::spawn(move || {
        let mut cmd = std::process::Command::new("curl.exe");
        cmd.args([
            "-sL",
            "--ssl-no-revoke",
            "-m",
            "10",
            "-H",
            "User-Agent: NiuDrop",
            "-H",
            "Accept: application/vnd.github+json",
            "https://api.github.com/repos/niustark/Niudrop/releases?per_page=10",
        ]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let cur = env!("CARGO_PKG_VERSION");
        let mut found = false;
        let mut fetched = false;
        if let Ok(o) = cmd.output() {
            if let Ok(text) = String::from_utf8(o.stdout) {
                if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&text) {
                    fetched = true;
                    for r in arr {
                        if r["draft"].as_bool().unwrap_or(false) {
                            continue;
                        }
                        let tag = r["tag_name"].as_str().unwrap_or("").to_string();
                        let clean = tag.trim_start_matches(['v', 'V']);
                        if version_gt(clean, cur) {
                            let _ = tx.send((
                                0,
                                json!({
                                    "event": "update",
                                    "tag": tag,
                                    "url": LANZOU_URL,
                                    "prerelease": r["prerelease"].as_bool().unwrap_or(clean.contains('-'))
                                }),
                            ));
                            if manual {
                                let _ = tx.send((0, json!({"event": "update_result", "msg": format!("发现新版本 {tag}")})));
                            }
                            found = true;
                            break;
                        }
                    }
                }
            }
        }
        if manual && !found {
            let msg = if fetched {
                format!("当前已是最新版本 v{cur}")
            } else {
                "检查更新失败，请检查网络后重试".to_string()
            };
            let _ = tx.send((0, json!({"event": "update_result", "msg": msg})));
        }
    });
}

fn main() {
    if let Ok(outp) = std::env::var("NIUDROP_MI_REGTEST") {
        let r = xiaomi_login::self_test_register().unwrap_or_else(|e| format!("ERR: {e}"));
        let _ = std::fs::write(outp, r);
        return;
    }
    // 单实例：如果已经有 NiuDrop 在运行，直接把它的主窗口唤出来并退出本次启动
    #[cfg(windows)]
    {
        if tray::already_running() {
            tray::activate_existing();
            return;
        }
    }
    // 先声明 Per-Monitor V2 DPI 感知，保证窗口坐标/大小都是物理像素，右下角停靠才准确
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
            SetThreadDpiAwarenessContext,
        };
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let settings = load_settings();
    let (tx, rx) = channel::<(u8, Value)>();
    // 启动后后台检查 GitHub Release 是否有新版本（有则顶部弹出更新提示条）
    {
        let tx_upd = tx.clone();
        std::thread::spawn(move || {
            if std::env::var_os("NIUDROP_UPDATE_DEMO").is_some() {
                std::thread::sleep(Duration::from_millis(700));
                let _ = tx_upd.send((
                    0,
                    json!({
                        "event": "update",
                        "tag": "v0.2.0",
                        "url": "https://github.com/niustark/Niudrop/releases",
                        "prerelease": true
                    }),
                ));
                return;
            }
            // 启动 10 秒后再检测新版本，避免和启动流程抢资源
            std::thread::sleep(Duration::from_secs(10));
            let mut cmd = std::process::Command::new("curl.exe");
            cmd.args([
                "-sL",
                "--ssl-no-revoke",
                "-m",
                "8",
                "-H",
                "User-Agent: NiuDrop",
                "-H",
                "Accept: application/vnd.github+json",
                "https://api.github.com/repos/niustark/Niudrop/releases?per_page=10",
            ]);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW，避免启动时闪控制台
            }
            let out = cmd.output();
            let Ok(o) = out else { return };
            let Ok(text) = String::from_utf8(o.stdout) else { return };
            let Ok(v) = serde_json::from_str::<Value>(&text) else { return };
            let cur = env!("CARGO_PKG_VERSION");
            let Some(arr) = v.as_array() else { return };
            for r in arr {
                if r["draft"].as_bool().unwrap_or(false) {
                    continue;
                }
                let tag = r["tag_name"].as_str().unwrap_or("").to_string();
                let clean = tag.trim_start_matches(['v', 'V']);
                if version_gt(clean, cur) {
                    let _ = tx_upd.send((
                        0,
                        json!({
                            "event": "update",
                            "tag": tag,
                            "url": LANZOU_URL,
                            "prerelease": r["prerelease"].as_bool().unwrap_or(clean.contains('-'))
                        }),
                    ));
                    break;
                }
            }
        });
    }
    application().run(move |cx: &mut App| {
        let name_edit = Edit::make(cx, settings.device_name.clone(), false);
        let folder_edit = Edit::make(cx, settings.folder.clone(), false);
        let ip = local_ipv4();
        let tx_main = tx.clone();
        let settings_main = settings.clone();
        // 初始位置先随便给个合法 bounds，窗口一创建就在 builder 里用 Win32 停靠到右下角
        let (init_x, init_y) = {
            #[cfg(windows)]
            {
                winfloat::initial_main_pos()
            }
            #[cfg(not(windows))]
            {
                (100.0, 100.0)
            }
        };
        let bounds = Bounds::new(gpui::point(px(init_x), px(init_y)), size(px(468.0), px(700.0)));
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                kind: WindowKind::PopUp,
                is_minimizable: false,
                is_resizable: false,
                ..Default::default()
            },
            move |window, cx| {
                #[cfg(windows)]
                {
                    if let Some(h) = winfloat::hwnd_of(window) {
                        tray::set_main(h);
                        tray::start();
                    }
                    window.on_window_should_close(cx, |_window, _cx| {
                        if tray::is_quitting() {
                            true
                        } else {
                            // 点标题栏 × / Alt+F4：隐藏到托盘而不是退出
                            tray::hide_main();
                            false
                        }
                    });
                }
                let tx_for_poll = tx_main.clone();
                let entity = cx.new(|cx| {
                    let mut app = NiuDrop {
                        page: Page::Home,
                        settings: settings_main.clone(),
                        ip,
                        prefix: 24,
                        peers: Vec::new(),
                        history: Vec::new(),
                        hist_tab: 0,
                        show_all_history: false,
                        pending_send: None,
                        incoming: None,
                        notice: String::new(),
                        about_update_msg: String::new(),
                        hw_status: "未启动".into(),
                        mi_status: "未启动".into(),
                        hw_child: None,
                        hw_in: None,
                        mi_child: None,
                        mi_in: None,
                        rx,
                        tx: tx_for_poll,
                        name_edit,
                        folder_edit,
                        demo_peer: false,
                        send_speed: 0.0,
                        send_sample: None,
                        send_active: false,
                        send_asking: false,
                        send_done: 0,
                        send_total: 0,
                        send_peer: String::new(),
                        selected_default: None,
                        docked: false,
                        rail_open: true,
                        hw_last_try: None,
                        mi_last_try: None,
                        mi_logging_in: false,
                        mi_qr: None,
                        mi_error: String::new(),
                        saved_at: None,
                        update_info: None,
                        update_dismissed: false,
                        activation_sub: None,
                    };
                    if app.settings.huawei {
                        app.start_huawei(cx);
                    }
                    if app.settings.xiaomi {
                        app.start_xiaomi(cx);
                    }
                    if std::env::var_os("NIUDROP_DEMO").is_some() {
                        let demo_devices: [(&str, &str, &str); 8] = [
                            ("铁牛的Xiaomi 17 Ultra", "Xiaomi 17 Ultra", "xiaomi"),
                            ("铁牛的MatePad Air", "HUAWEI MatePad Air", "huawei"),
                            ("华为 Mate 70 Pro", "HUAWEI Mate 70 Pro", "huawei"),
                            ("小米 Pad 7", "Xiaomi Pad 7", "xiaomi"),
                            ("书房的 MateBook", "HUAWEI MateBook", "huawei"),
                            ("客厅的 MatePad", "HUAWEI MatePad 11", "huawei"),
                            ("Xiaomi 15", "Xiaomi 15", "xiaomi"),
                            ("HUAWEI Pura 80", "HUAWEI Pura 80", "huawei"),
                        ];
                        for (i, (name, model, proto)) in demo_devices.into_iter().enumerate() {
                            app.peers.push(PeerInfo {
                                id: format!("demo-{i}"),
                                name: name.into(),
                                model: model.into(),
                                proto,
                            });
                        }
                        app.settings.default_devices = vec!["demo-0".into()];
                        app.history.push(HistItem {
                            name: "Annotation_20261112_232206.jpg".into(),
                            folder: r"D:\Backup\Downloads\Niudrop".into(),
                            peer: "铁牛的MatePad Air".into(),
                            path: r"D:\Backup\Downloads\Niudrop\Annotation_20261112_232206.jpg".into(),
                            dir: 0,
                        });
                        app.history.push(HistItem {
                            name: "REC_20261217_203345.mp4".into(),
                            folder: r"D:\Backup\Downloads\Niudrop".into(),
                            peer: "牛牛牛的Xiaomi 17 Ultra".into(),
                            path: r"D:\Backup\Downloads\Niudrop\REC_20261217_203345.mp4".into(),
                            dir: 1,
                        });
                    }
                    // 轮询子进程事件；首页按约 30fps 刷新以驱动雷达扫描动画
                    cx.spawn(async move |weak, cx| loop {
                        let delay = weak
                            .update(cx, |this, _| {
                                if this.page == Page::Home {
                                    Duration::from_millis(33)
                                } else {
                                    Duration::from_millis(200)
                                }
                            })
                            .unwrap_or(Duration::from_millis(200));
                        cx.background_executor().timer(delay).await;
                        if weak
                            .update(cx, |this, cx| {
                                this.pump(cx);
                                cx.notify();
                            })
                            .is_err()
                        {
                            break;
                        }
                    })
                    .detach();
                    app
                });
                // 主窗口失焦（点击桌面/其他程序空白处）时自动隐藏到托盘
                #[cfg(windows)]
                {
                    entity.update(cx, |app, cx| {
                        app.activation_sub = Some(cx.observe_window_activation(
                            window,
                            |_app, window, _cx| {
                                if !window.is_window_active()
                                    && std::env::var_os("NIUDROP_DEMO").is_none()
                                    && !tray::is_quitting()
                                    && !tray::dialog_open()
                                {
                                    tray::hide_main_auto();
                                }
                            },
                        ));
                    });
                }
                // 拖动文件时弹出的悬浮投递框（默认隐藏，检测到拖动文件时显示）
                let main_entity = entity.clone();
                // 首帧先放在主窗口内部、主窗口后面完成初始化绘制（用户看不到），随后移到屏幕外隐藏
                let (mx, my) = winfloat::initial_main_pos();
                // 首帧就使用最终尺寸 500x100，避免之后 SetWindowPos 改尺寸时 GPUI 仍按初始小尺寸布局，
                // 导致卡片底部留出一条白边、看起来像两层边框
                let fb = Bounds::new(
                    gpui::point(px(mx), px(my)),
                    size(px(FLOAT_W), px(FLOAT_H)),
                );
                cx.open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(fb)),
                        titlebar: None,
                        kind: WindowKind::PopUp,
                        focus: false,
                        is_minimizable: false,
                        is_resizable: false,
                        window_background: gpui::WindowBackgroundAppearance::Transparent,
                        ..Default::default()
                    },
                    move |window, cx| {
                        let hwnd = winfloat::hwnd_of(window).unwrap_or(0);
                        if hwnd != 0 {
                            winfloat::setup(hwnd);
                            #[cfg(windows)]
                            {
                                tray::set_float(hwnd);
                                let main_h = tray::main_hwnd();
                                if main_h != 0 {
                                    winfloat::place_behind(hwnd, main_h);
                                }
                            }
                        }
                        cx.new(|cx| FloatView::new(main_entity.clone(), hwnd, cx))
                    },
                )
                .detach_and_log_err(cx);
                entity
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

const FLOAT_W: f32 = 500.0;
const FLOAT_H: f32 = 100.0;

struct FloatView {
    app: gpui::Entity<NiuDrop>,
    hwnd: isize,
    shown: bool,
    hold_since: Option<std::time::Instant>,
}

impl FloatView {
    fn new(app: gpui::Entity<NiuDrop>, hwnd: isize, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |weak, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            if weak.update(cx, |v, cx| v.poll(cx)).is_err() {
                break;
            }
        })
        .detach();
        // 等首帧真正呈现后再移出屏幕，避免 GPUI 窗口从未在屏幕内绘制过导致空白
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(700))
                .await;
            let _ = weak.update(cx, |v, _cx| {
                if !v.shown {
                    winfloat::hide(v.hwnd);
                }
            });
        })
        .detach();
        Self {
            app,
            hwnd,
            shown: false,
            hold_since: None,
        }
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        if self.hwnd == 0 {
            return;
        }
        let (enabled, edge, transfer) = {
            let a = self.app.read(cx);
            (
                a.settings.drag_float,
                a.settings.dock_edge.clone(),
                a.send_active || a.incoming.is_some(),
            )
        };
        if !enabled && !transfer {
            if self.shown {
                winfloat::hide(self.hwnd);
                self.shown = false;
            }
            self.hold_since = None;
            return;
        }
        if transfer {
            self.hold_since = None;
            if !self.shown {
                winfloat::show(self.hwnd, &edge, FLOAT_W, FLOAT_H);
                self.shown = true;
            }
            cx.notify();
            return;
        }
        if winfloat::is_dragging() || std::env::var_os("NIUDROP_FLOAT_DEMO").is_some() {
            let since = *self.hold_since.get_or_insert_with(std::time::Instant::now);
            if !self.shown && since.elapsed() >= Duration::from_millis(280) {
                winfloat::show(self.hwnd, &edge, FLOAT_W, FLOAT_H);
                self.shown = true;
                cx.notify();
            }
        } else {
            self.hold_since = None;
            if self.shown {
                winfloat::hide(self.hwnd);
                self.shown = false;
            }
        }
    }
}

impl Render for FloatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.hwnd == 0 {
            if let Some(raw) = winfloat::hwnd_of(window) {
                self.hwnd = raw;
                winfloat::setup(raw);
            }
        }
        let (n, has_defaults, transfer, asking, peer, done, total, speed, incoming) = {
            let a = self.app.read(cx);
            (
                a.peers.len(),
                !a.settings.default_devices.is_empty(),
                a.send_active,
                a.send_asking,
                a.send_peer.clone(),
                a.send_done,
                a.send_total,
                a.send_speed,
                a.incoming.as_ref().map(|i| {
                    (i.sender.clone(), i.done, i.total, i.speed, i.state)
                }),
            )
        };
        let title = if has_defaults {
            "拖到这里，直接发给默认设备".to_string()
        } else {
            "拖到这里，发送到附近设备".to_string()
        };
        let mut card = div()
            .id("niudrop-float")
            .flex()
            .flex_row()
            .items_center()
            .size_full()
            .gap(px(14.))
            .px(px(24.))
            .bg(rgb(WHITE))
            .rounded(px(26.))
            .border_1()
            .border_color(rgb(0xd4d4dc))
            .font_family("Microsoft YaHei UI")
            .text_color(rgb(FG))
            .on_drop(cx.listener(|this, drop: &ExternalPaths, _, cx| {
                let files: Vec<String> = drop
                    .paths()
                    .iter()
                    .map(|p| p.to_string_lossy().to_string())
                    .collect();
                let app = this.app.clone();
                app.update(cx, |app, cx| app.send_dropped_files(files, cx));
            }));
        if transfer {
            let frac = if total > 0 {
                (done as f32 / total as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let fill_w = (frac * 280.0).max(0.0);
            let send_title = if asking {
                if peer.trim().is_empty() {
                    "等待对方确认…".to_string()
                } else {
                    format!("正在发送到 {}", peer)
                }
            } else if peer.trim().is_empty() {
                "正在发送…".to_string()
            } else {
                format!("正在发送到 {}", peer)
            };
            let meta = if asking {
                "等待对方在手机上确认…".to_string()
            } else if total == 0 {
                "准备中…".to_string()
            } else {
                let pct = frac * 100.0;
                let eta = if speed > 1024.0 && total > done {
                    let secs = (total - done) as f64 / speed;
                    if secs < 60.0 {
                        format!("{:.0} 秒", secs.max(1.0))
                    } else if secs < 3600.0 {
                        format!("{} 分 {:02} 秒", (secs / 60.0) as u64, (secs % 60.0) as u64)
                    } else {
                        format!(
                            "{} 时 {:02} 分",
                            (secs / 3600.0) as u64,
                            ((secs % 3600.0) / 60.0) as u64
                        )
                    }
                } else {
                    "--".to_string()
                };
                format!(
                    "{:.0}% · {:.1}/{:.1} MB · {:.1} MB/s · 剩余 {}",
                    pct,
                    done as f64 / 1048576.0,
                    total as f64 / 1048576.0,
                    speed / 1048576.0,
                    eta
                )
            };
            card = card
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(56.))
                        .h(px(56.))
                        .rounded_full()
                        .bg(rgb(0xf1f1f5))
                        .child(
                            div()
                                .text_size(px(26.))
                                .text_color(rgb(0x5a5a66))
                                .child("↑"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_grow(1.)
                        .min_w_0()
                        .gap(px(7.))
                        .child(
                            div()
                                .text_size(px(16.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .overflow_hidden()
                                .truncate()
                                .child(send_title),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(8.))
                                .rounded_full()
                                .bg(rgb(0xe8e8ee))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(px(fill_w))
                                        .rounded_full()
                                        .bg(rgb(PRIMARY)),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(MUTED))
                                .overflow_hidden()
                                .truncate()
                                .child(meta),
                        ),
                );
            return card;
        }
        if let Some((sender, done, total, speed, state)) = incoming {
            let frac = if total > 0 {
                (done as f32 / total as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let fill_w = (frac * 280.0).max(0.0);
            let who = if sender.trim().is_empty() {
                "手机".to_string()
            } else {
                sender
            };
            let recv_title = if state == 0 {
                "手机正在推送文件…".to_string()
            } else {
                format!("正在接收来自 {} 的文件", who)
            };
            let meta = if state == 0 {
                "等待确认接收…".to_string()
            } else if total == 0 {
                "准备中…".to_string()
            } else {
                let pct = frac * 100.0;
                let eta = if speed > 1024.0 && total > done {
                    let secs = (total - done) as f64 / speed;
                    if secs < 60.0 {
                        format!("{:.0} 秒", secs.max(1.0))
                    } else if secs < 3600.0 {
                        format!("{} 分 {:02} 秒", (secs / 60.0) as u64, (secs % 60.0) as u64)
                    } else {
                        format!(
                            "{} 时 {:02} 分",
                            (secs / 3600.0) as u64,
                            ((secs % 3600.0) / 60.0) as u64
                        )
                    }
                } else {
                    "--".to_string()
                };
                format!(
                    "{:.0}% · {:.1}/{:.1} MB · {:.1} MB/s · 剩余 {}",
                    pct,
                    done as f64 / 1048576.0,
                    total as f64 / 1048576.0,
                    speed / 1048576.0,
                    eta
                )
            };
            card = card
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(56.))
                        .h(px(56.))
                        .rounded_full()
                        .bg(rgb(0xf1f1f5))
                        .child(
                            div()
                                .text_size(px(26.))
                                .text_color(rgb(0x5a5a66))
                                .child("↓"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_grow(1.)
                        .min_w_0()
                        .gap(px(7.))
                        .child(
                            div()
                                .text_size(px(16.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .overflow_hidden()
                                .truncate()
                                .child(recv_title),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(8.))
                                .rounded_full()
                                .bg(rgb(0xe8e8ee))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(px(fill_w))
                                        .rounded_full()
                                        .bg(rgb(PRIMARY)),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(rgb(MUTED))
                                .overflow_hidden()
                                .truncate()
                                .child(meta),
                        ),
                );
            return card;
        }
        card.child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .w(px(56.))
                .h(px(56.))
                .rounded_full()
                .bg(rgb(0xf1f1f5))
                .child(
                    div()
                        .text_size(px(30.))
                        .text_color(rgb(0x5a5a66))
                        .child("◎"),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_grow(1.)
                .min_w_0()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(19.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(MUTED))
                        .child("松手即可通过 Wi-Fi 直传到设备"),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(11.))
                .py(px(6.))
                .rounded_full()
                .bg(rgb(SOFT))
                .border_1()
                .border_color(rgb(0xe2e2e7))
                .child(div().w(px(9.)).h(px(9.)).rounded_full().bg(rgb(CHARCOAL)))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgb(0x3a3a40))
                        .child(format!("{n} 台在线")),
                ),
        )
    }
}

#[cfg(windows)]
mod winfloat {
    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITORINFO, MONITOR_DEFAULTTONEAREST, MonitorFromPoint,
    };
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetCursorPos, GetForegroundWindow, HWND_TOPMOST, SWP_NOACTIVATE,
        SWP_SHOWWINDOW, SetWindowPos,
    };

    pub fn hwnd_of(window: &gpui::Window) -> Option<isize> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::Win32(h) = handle.as_raw() else {
            return None;
        };
        Some(h.hwnd.get() as isize)
    }

    pub fn setup(hwnd: isize) {
        // 去掉系统给弹出窗口加的标题栏/边框（否则悬浮窗会出现两层边），保留可绘制内容
        unsafe {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                GetWindowLongW, SetWindowLongW, SetWindowPos, GWL_STYLE, SWP_FRAMECHANGED,
                SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_BORDER, WS_CAPTION,
                WS_DLGFRAME, WS_POPUP, WS_THICKFRAME,
            };
            let style = GetWindowLongW(hwnd as HWND, GWL_STYLE) as u32;
            let new_style = (style
                & !(WS_CAPTION | WS_THICKFRAME | WS_BORDER | WS_DLGFRAME))
                | WS_POPUP;
            SetWindowLongW(hwnd as HWND, GWL_STYLE, new_style as i32);
            SetWindowPos(
                hwnd as HWND,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }

    pub fn place_behind(hwnd: isize, other: isize) {
        unsafe {
            SetWindowPos(
                hwnd as HWND,
                other as HWND,
                0,
                0,
                0,
                0,
                0x0001 | 0x0002 | SWP_NOACTIVATE,
            );
        }
    }

    pub fn hide(hwnd: isize) {
        unsafe {
            // 不用 ShowWindow(SW_HIDE)：GPUI 窗口重新显示后不会重绘内容，改成移到屏幕外
            SetWindowPos(
                hwnd as HWND,
                std::ptr::null_mut(),
                -10000,
                -10000,
                0,
                0,
                0x0001 | SWP_NOACTIVATE | 0x0004,
            );
        }
    }

    /// 主窗口创建时的初始位置直接放在工作区右下角，避免先在左上角闪一下再挪过去
    pub fn initial_main_pos() -> (f32, f32) {
        unsafe {
            let mut work = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            let ok = windows_sys::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(
                windows_sys::Win32::UI::WindowsAndMessaging::SPI_GETWORKAREA,
                0,
                &mut work as *mut _ as *mut core::ffi::c_void,
                0,
            );
            if ok == 0 || work.right <= work.left || work.bottom <= work.top {
                return (100.0, 100.0);
            }
            let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForSystem();
            let scale = if dpi >= 96 { dpi as f32 / 96.0 } else { 1.0 };
            let x = work.right as f32 / scale - 12.0 - 468.0;
            let y = work.bottom as f32 / scale - 12.0 - 700.0;
            (x.max(0.0), y.max(0.0))
        }
    }

    pub fn show(hwnd: isize, edge: &str, w_log: f32, h_log: f32) {
        unsafe {
            // 跟随鼠标所在显示器（支持多屏 / 不同分辨率与缩放），避免固定在主屏尺寸导致副屏显示不全
            let mut cursor = POINT { x: 0, y: 0 };
            let _ = GetCursorPos(&mut cursor);
            let mon = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
            let mut dx = 96u32;
            let mut dy = 96u32;
            if !mon.is_null() {
                let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            }
            let scale = if dx >= 96 { dx as f32 / 96.0 } else { 1.0 };
            let mut work = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            let mut ok = 0;
            if !mon.is_null() {
                let mut mi: MONITORINFO = std::mem::zeroed();
                mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                if GetMonitorInfoW(mon, &mut mi) != 0 {
                    work = mi.rcWork;
                    ok = 1;
                }
            }
            if ok == 0 {
                ok = windows_sys::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(
                    windows_sys::Win32::UI::WindowsAndMessaging::SPI_GETWORKAREA,
                    0,
                    &mut work as *mut _ as *mut core::ffi::c_void,
                    0,
                );
            }
            if ok == 0 || work.right <= work.left || work.bottom <= work.top {
                return;
            }
            let area_w = work.right - work.left;
            let area_h = work.bottom - work.top;
            let w = ((w_log * scale).round() as i32).min(area_w);
            let h = ((h_log * scale).round() as i32).min(area_h);
            let gap = (24.0 * scale).round() as i32;
            let cx_ = work.left + (area_w - w) / 2;
            let cy = work.top + (area_h - h) / 2;
            let (mut x, mut y) = match edge {
                "left" => (work.left + gap, cy),
                "top" => (cx_, work.top + gap),
                "bottom" => (work.right - gap - w, work.bottom - gap - h),
                _ => (work.right - gap - w, cy),
            };
            // 兜底：无论屏幕多小、停靠边距多大，都保证窗口完整落在当前显示器工作区内
            let max_x = (work.right - w).max(work.left);
            let max_y = (work.bottom - h).max(work.top);
            x = x.clamp(work.left, max_x);
            y = y.clamp(work.top, max_y);
            // 透明窗口 + GPU 圆角（不再用 SetWindowRgn 1 位裁剪，避免圆角锯齿）
            SetWindowPos(
                hwnd as HWND,
                HWND_TOPMOST,
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            // 通知 GPUI 强制重绘一帧，避免显示后只有空白底
            windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                hwnd as HWND,
                0x0404,
                0,
                0,
            );
        }
    }

    fn fg_is_drag_source() -> bool {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.is_null() {
                return true;
            }
            let mut buf = [0u16; 64];
            let n = GetClassNameW(fg, buf.as_mut_ptr(), 64);
            if n <= 0 {
                return false;
            }
            let name = String::from_utf16_lossy(&buf[..n as usize]);
            matches!(
                name.as_str(),
                "CabinetWClass"
                    | "Progman"
                    | "WorkerW"
                    | "Chrome_WidgetWin_1"
                    | "ApplicationFrameWindow"
            )
        }
    }

    pub fn is_dragging() -> bool {
        let down = unsafe { (GetAsyncKeyState(1) as u16 & 0x8000) != 0 };
        down && fg_is_drag_source()
    }
}

#[cfg(not(windows))]
mod winfloat {
    pub fn hwnd_of(_window: &gpui::Window) -> Option<isize> {
        None
    }
    pub fn setup(_hwnd: isize) {}
    pub fn place_behind(_hwnd: isize, _other: isize) {}
    pub fn hide(_hwnd: isize) {}
    pub fn show(_hwnd: isize, _edge: &str, _w: f32, _h: f32) {}
    pub fn initial_main_pos() -> (f32, f32) {
        (100.0, 100.0)
    }
    pub fn is_dragging() -> bool {
        false
    }
}

#[cfg(windows)]
mod tray {
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
        NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect, Shell_NotifyIconW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_SELECTED};
    use windows_sys::core::PCWSTR;

    static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
    static FLOAT_HWND: AtomicIsize = AtomicIsize::new(0);
    static QUITTING: AtomicBool = AtomicBool::new(false);
    static STARTED: AtomicBool = AtomicBool::new(false);
    static FOUND: AtomicIsize = AtomicIsize::new(0);
    static LAST_AUTOHIDE: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    static DIALOG_OPEN: AtomicBool = AtomicBool::new(false);

    const WM_TRAY: u32 = WM_APP + 1;

    /// 单实例：命名互斥体已存在说明已有实例在跑
    pub fn already_running() -> bool {
        unsafe {
            let name = wide("Local\\NiuDropSingleInstance");
            let h = windows_sys::Win32::System::Threading::CreateMutexW(
                std::ptr::null(),
                1,
                name.as_ptr(),
            );
            if h.is_null() {
                return false;
            }
            windows_sys::Win32::Foundation::GetLastError()
                == windows_sys::Win32::Foundation::ERROR_ALREADY_EXISTS
        }
    }

    unsafe extern "system" fn find_main_proc(h: HWND, _l: LPARAM) -> i32 {
        unsafe {
            let mut cls = [0u16; 64];
            let n = GetClassNameW(h, cls.as_mut_ptr(), 64);
            if n > 0 && String::from_utf16_lossy(&cls[..n as usize]) == "Zed::Window" {
                let mut r =
                    windows_sys::Win32::Foundation::RECT { left: 0, top: 0, right: 0, bottom: 0 };
                GetWindowRect(h, &mut r);
                if r.right - r.left > 300 && r.bottom - r.top > 500 {
                    FOUND.store(h as isize, Ordering::SeqCst);
                    return 0;
                }
            }
        }
        1
    }

    /// 再次启动时把已有主窗口从托盘唤出来
    pub fn activate_existing() {
        unsafe {
            FOUND.store(0, Ordering::SeqCst);
            EnumWindows(Some(find_main_proc), 0);
            let h = FOUND.load(Ordering::SeqCst);
            if h != 0 {
                let hw = h as HWND;
                ShowWindow(hw, SW_SHOWNORMAL);
                SetForegroundWindow(hw);
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn set_main(hwnd: isize) {
        MAIN_HWND.store(hwnd, Ordering::SeqCst);
    }

    pub fn set_float(hwnd: isize) {
        FLOAT_HWND.store(hwnd, Ordering::SeqCst);
    }

    pub fn is_quitting() -> bool {
        QUITTING.load(Ordering::SeqCst)
    }

    pub fn main_hwnd() -> isize {
        MAIN_HWND.load(Ordering::SeqCst)
    }

    pub fn set_dialog_open(open: bool) {
        DIALOG_OPEN.store(open, Ordering::SeqCst);
    }

    pub fn dialog_open() -> bool {
        DIALOG_OPEN.load(Ordering::SeqCst)
    }

    /// 点 × 时隐藏主窗口到托盘
    pub fn hide_main() {
        let h = MAIN_HWND.load(Ordering::SeqCst);
        if h != 0 {
            unsafe {
                ShowWindow(h as HWND, SW_HIDE);
            }
        }
    }

    /// 点击其他程序/空白处导致失焦时隐藏主窗口
    pub fn hide_main_auto() {
        if let Ok(mut t) = LAST_AUTOHIDE.lock() {
            *t = Some(std::time::Instant::now());
        }
        hide_main();
    }

    pub fn show_main() {
        let h = MAIN_HWND.load(Ordering::SeqCst);
        if h != 0 {
            if let Ok(mut t) = LAST_AUTOHIDE.lock() {
                *t = None;
            }
            unsafe {
                ShowWindow(h as HWND, SW_SHOWNORMAL);
                SetWindowPos(h as HWND, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
                SetWindowPos(h as HWND, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
                SetForegroundWindow(h as HWND);
            }
        }
    }

    fn quit() {
        QUITTING.store(true, Ordering::SeqCst);
        unsafe {
            let m = MAIN_HWND.load(Ordering::SeqCst);
            if m != 0 {
                PostMessageW(m as HWND, WM_CLOSE, 0, 0);
            }
            let f = FLOAT_HWND.load(Ordering::SeqCst);
            if f != 0 {
                PostMessageW(f as HWND, WM_CLOSE, 0, 0);
            }
        }
    }

    unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        unsafe {
            match msg {
                WM_TRAY => {
                    let ev = (lparam & 0xffff) as u32;
                    if ev == WM_LBUTTONUP {
                        let h = MAIN_HWND.load(Ordering::SeqCst);
                        if h != 0 {
                            let hw = h as HWND;
                            if IsWindowVisible(hw) != 0 && IsIconic(hw) == 0 {
                                hide_main();
                            } else {
                                // 点击托盘图标时窗口刚因失焦自动隐藏，这一下视为“关闭”而不是重新打开
                                let just_auto_hidden = LAST_AUTOHIDE
                                    .lock()
                                    .ok()
                                    .and_then(|t| *t)
                                    .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(350));
                                if !just_auto_hidden {
                                    show_main();
                                }
                            }
                        }
                    } else if ev == WM_RBUTTONUP {
                        let mut pt = POINT { x: 0, y: 0 };
                        GetCursorPos(&mut pt);
                        let menu = CreatePopupMenu();
                        if !menu.is_null() {
                            let b = wide("退出");
                            let mut mii: MENUITEMINFOW = std::mem::zeroed();
                            mii.cbSize = std::mem::size_of::<MENUITEMINFOW>() as u32;
                            mii.fMask = MIIM_FTYPE | MIIM_ID | MIIM_DATA | MIIM_STATE;
                            mii.fType = MFT_OWNERDRAW;
                            mii.fState = MFS_ENABLED;
                            mii.wID = 1;
                            mii.dwItemData = b.as_ptr() as usize;
                            InsertMenuItemW(menu, 0, 1, &mii);
                            SetForegroundWindow(hwnd);
                            // 菜单出现在托盘图标右上方，左下角对齐图标右上角
                            let mut wa: windows_sys::Win32::Foundation::RECT =
                                std::mem::zeroed();
                            let ok = SystemParametersInfoW(
                                SPI_GETWORKAREA,
                                0,
                                &mut wa as *mut _ as *mut core::ffi::c_void,
                                0,
                            );
                            let mut nii: NOTIFYICONIDENTIFIER = std::mem::zeroed();
                            nii.cbSize = std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32;
                            nii.hWnd = hwnd;
                            nii.uID = 1;
                            let mut icon_rc: windows_sys::Win32::Foundation::RECT =
                                std::mem::zeroed();
                            let got_rc = Shell_NotifyIconGetRect(&nii, &mut icon_rc) >= 0;
                            let anchor_x = if got_rc { icon_rc.right } else { pt.x };
                            let (mx, my) = if got_rc {
                                (anchor_x, icon_rc.top)
                            } else if ok != 0 {
                                (anchor_x, wa.bottom)
                            } else {
                                (anchor_x, pt.y)
                            };
                            let cmd = TrackPopupMenu(
                                menu,
                                TPM_RETURNCMD
                                    | TPM_NONOTIFY
                                    | TPM_RIGHTBUTTON
                                    | TPM_LEFTALIGN
                                    | TPM_BOTTOMALIGN,
                                mx,
                                my,
                                0,
                                hwnd,
                                std::ptr::null(),
                            );
                            DestroyMenu(menu);
                            if cmd == 1 {
                                quit();
                            }
                        }
                    }
                    0
                }
                WM_MEASUREITEM => {
                    let mis = &mut *(lparam as *mut MEASUREITEMSTRUCT);
                    mis.itemHeight = 50;
                    mis.itemWidth = 150;
                    1
                }
                WM_DRAWITEM => {
                    use windows_sys::Win32::Graphics::Gdi::{
                        CreateFontW, CreateSolidBrush, DT_CENTER, DT_SINGLELINE, DT_VCENTER,
                        DeleteObject, DrawTextW, FillRect, SelectObject, SetBkMode, SetTextColor,
                        TRANSPARENT,
                    };
                    let dis = &*(lparam as *const DRAWITEMSTRUCT);
                    let hdc = dis.hDC;
                    let mut rc = dis.rcItem;
                    let hot = (dis.itemState & ODS_SELECTED) != 0;
                    let bg = CreateSolidBrush(if hot { 0x00E2E2E2 } else { 0x00F2F2F2 });
                    FillRect(hdc, &rc, bg);
                    DeleteObject(bg);
                    SetBkMode(hdc, TRANSPARENT as i32);
                    SetTextColor(hdc, 0x00332C2C);
                    let face = wide("Microsoft YaHei UI");
                    let hf = CreateFontW(-20, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
                    let old = if hf.is_null() {
                        std::ptr::null_mut()
                    } else {
                        SelectObject(hdc, hf)
                    };
                    let text = dis.itemData as *const u16;
                    if !text.is_null() {
                        DrawTextW(
                            hdc,
                            text,
                            -1,
                            &mut rc,
                            DT_SINGLELINE | DT_VCENTER | DT_CENTER,
                        );
                    }
                    if !hf.is_null() {
                        SelectObject(hdc, old);
                        DeleteObject(hf);
                    }
                    1
                }
                WM_DESTROY => {
                    PostQuitMessage(0);
                    0
                }
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        }
    }

    /// 启动托盘线程（隐藏消息窗口 + 任务栏托盘图标）
    pub fn start() {
        if STARTED.swap(true, Ordering::SeqCst) {
            return;
        }
        std::thread::Builder::new()
            .name("niudrop-tray".into())
            .spawn(|| unsafe {
                let hinst = GetModuleHandleW(std::ptr::null());
                let cls = wide("NiuDropTrayWnd");
                let wc = WNDCLASSW {
                    style: 0,
                    lpfnWndProc: Some(wnd_proc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: hinst,
                    hIcon: std::ptr::null_mut(),
                    hCursor: std::ptr::null_mut(),
                    hbrBackground: std::ptr::null_mut(),
                    lpszMenuName: std::ptr::null(),
                    lpszClassName: cls.as_ptr(),
                };
                RegisterClassW(&wc);
                let hwnd = CreateWindowExW(
                    0,
                    cls.as_ptr(),
                    cls.as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    hinst,
                    std::ptr::null_mut(),
                );
                if hwnd.is_null() {
                    return;
                }
                let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
                nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                nid.hWnd = hwnd;
                nid.uID = 1;
                nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
                nid.uCallbackMessage = WM_TRAY;
                nid.hIcon = LoadImageW(
                    hinst,
                    2 as PCWSTR,
                    IMAGE_ICON,
                    0,
                    0,
                    LR_DEFAULTCOLOR | LR_SHARED,
                );
                if nid.hIcon.is_null() {
                    nid.hIcon = LoadIconW(std::ptr::null_mut(), 32512 as PCWSTR);
                }
                let tip = wide("NiuDrop");
                for (i, ch) in tip.iter().enumerate().take(127) {
                    nid.szTip[i] = *ch;
                }
                Shell_NotifyIconW(NIM_ADD, &nid);

                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            })
            .ok();
    }
}