use crate::config;
use crate::db::{Device, Message};
use crate::icons::Icon;
use crate::fsops;
use crate::state::AppState;
use eframe::egui;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

// ---------------- 主题（参考 nahidacpp_rust 控制台：米白淡绿 + 纯白卡片 + 草绿主色）----------------
const BG_TOP: egui::Color32 = egui::Color32::from_rgb(243, 250, 240);
const BG_BOTTOM: egui::Color32 = egui::Color32::from_rgb(233, 244, 226);
const CARD: egui::Color32 = egui::Color32::from_rgb(255, 255, 255);
const CARD_STROKE: egui::Color32 = egui::Color32::from_rgb(221, 235, 216);
const ACCENT: egui::Color32 = egui::Color32::from_rgb(79, 138, 91);
const ACCENT_DEEP: egui::Color32 = egui::Color32::from_rgb(61, 107, 73);
const MINT: egui::Color32 = egui::Color32::from_rgb(234, 244, 228);
const RUNNING: egui::Color32 = egui::Color32::from_rgb(76, 175, 106);
const CRASHED: egui::Color32 = egui::Color32::from_rgb(232, 105, 105);
const WARN: egui::Color32 = egui::Color32::from_rgb(226, 176, 56);
/// 橙色提示文字用更深一档的橙棕色：WARN 本身偏亮，小字号在白底上不够清楚。
const WARN_DEEP: egui::Color32 = egui::Color32::from_rgb(176, 111, 22);
const WARN_BG: egui::Color32 = egui::Color32::from_rgb(255, 247, 230);
const WARN_STROKE: egui::Color32 = egui::Color32::from_rgb(240, 210, 150);
const INFO: egui::Color32 = egui::Color32::from_rgb(47, 74, 56);
const MUTED: egui::Color32 = egui::Color32::from_rgb(92, 115, 101);
const FAINT: egui::Color32 = egui::Color32::from_rgb(124, 142, 128);
/// 弹窗标题栏配色：全局把 egui 默认的灰色标题栏换成主题淡绿；
/// 危险操作（删设备/删文件/清空会话）用淡红，等待同意用暖黄。
const TITLE_BG: egui::Color32 = egui::Color32::from_rgb(206, 231, 200);
const TITLE_PUSH_BG: egui::Color32 = egui::Color32::from_rgb(180, 218, 172);
const TITLE_DANGER_BG: egui::Color32 = egui::Color32::from_rgb(249, 214, 214);
const TITLE_WARN_BG: egui::Color32 = egui::Color32::from_rgb(253, 226, 171);
const ROW: egui::Color32 = egui::Color32::from_rgb(247, 251, 244);
const ROW_HOVER: egui::Color32 = egui::Color32::from_rgb(238, 247, 232);
const DIVIDER: egui::Color32 = egui::Color32::from_rgb(236, 244, 232);

#[derive(PartialEq, Eq, Clone, Copy)]
enum Tab {
    Home,
    Chat,
    Files,
    Devices,
    Services,
    Tunnel,
    Security,
    Settings,
}

/// 设置页的顶部卡片导航：每个分类一张卡片，点一下直接切换下面的内容。
#[derive(PartialEq, Eq, Clone, Copy)]
enum SetPage {
    Server,
    Startup,
    UiLock,
    Playback,
    Pairing,
    Logs,
    About,
}

impl SetPage {
    /// 顶部卡片页导航的顺序。
    const ALL: [(SetPage, &'static str, Icon); 7] = [
        (SetPage::Server, "服务器", Icon::Monitor),
        (SetPage::Startup, "启动与通知", Icon::Rocket),
        (SetPage::UiLock, "界面密码", Icon::Lock),
        (SetPage::Playback, "播放", Icon::Play),
        (SetPage::Pairing, "配对", Icon::Key),
        (SetPage::Logs, "运行日志", Icon::Doc),
        (SetPage::About, "关于", Icon::Info),
    ];
}

/// 「安全」页内部的分组（顶部卡片页导航）。
#[derive(PartialEq, Eq, Clone, Copy)]
enum SecPage {
    Overview,
    Firewall,
    Pairing,
    Remote,
    Gate,
    Tls,
}

impl SecPage {
    const ALL: [(SecPage, &'static str, Icon); 6] = [
        (SecPage::Overview, "概览", Icon::Home),
        (SecPage::Firewall, "防火墙", Icon::Shield),
        (SecPage::Pairing, "配对", Icon::Phone),
        (SecPage::Remote, "访问密钥", Icon::Key),
        (SecPage::Gate, "准入", Icon::Check),
        (SecPage::Tls, "传输", Icon::Lock),
    ];
}

/// 「设备」页内部的分组。
#[derive(PartialEq, Eq, Clone, Copy)]
enum DevPage {
    Paired,
    Blocked,
}

impl DevPage {
    const ALL: [(DevPage, &'static str, Icon); 2] = [
        (DevPage::Paired, "已配对", Icon::Phone),
        (DevPage::Blocked, "黑名单", Icon::Ban),
    ];
}

/// 「穿透」页内部的分组：总览 / IPv6 DDNS / frp / Nginx 反代 / 证书。
#[derive(PartialEq, Eq, Clone, Copy)]
enum TunPage {
    Overview,
    Direct,
    Frp,
    Nginx,
    Cert,
}

impl TunPage {
    const ALL: [(TunPage, &'static str, Icon); 5] = [
        (TunPage::Overview, "总览", Icon::Cloud),
        (TunPage::Direct, "IPv6 DDNS", Icon::Signal),
        (TunPage::Frp, "frp", Icon::Link),
        (TunPage::Nginx, "Nginx 反代", Icon::Plug),
        (TunPage::Cert, "证书", Icon::Lock),
    ];
}

/// 「服务」页内部的分组：总览 / 文件服务 / 远程桌面。
///
/// IPv6 DDNS / frp / Nginx 反代的配置统一在「穿透」页维护；服务页只在总览里显示状态。
#[derive(PartialEq, Eq, Clone, Copy)]
enum SvcPage {
    Overview,
    File,
    Remote,
}

impl SvcPage {
    const ALL: [(SvcPage, &'static str, Icon); 3] = [
        (SvcPage::Overview, "总览", Icon::Plug),
        (SvcPage::File, "文件服务", Icon::Folder),
        (SvcPage::Remote, "远程桌面", Icon::Monitor),
    ];
}

/// 「Nginx 反代」页内两类：DDNS 的代理配置（可用）/ frp 的 Nginx 配置（开发中占位）。
#[derive(PartialEq, Eq, Clone, Copy)]
enum NgPage {
    Ddns,
    Frp,
}

/// 穿透页三个配置教程窗口（IPv6 DDNS / frp / Nginx 反代）。
#[derive(PartialEq, Eq, Clone, Copy)]
enum GuideKind {
    Ipv6,
    Frp,
    Nginx,
}

fn guide_doc(kind: GuideKind) -> &'static crate::guides::Guide {
    match kind {
        GuideKind::Ipv6 => &crate::guides::IPV6,
        GuideKind::Frp => &crate::guides::FRP,
        GuideKind::Nginx => &crate::guides::NGINX,
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum FileView {
    List,
    Grid,
}

#[derive(Clone)]
struct DeleteConfirm {
    items: Vec<(String, String)>,
}

/// 消息正文的只读文本缓冲：`TextEdit` 一看到 `is_mutable() == false`
/// 就只做选择/复制，不会真的改字；这样既能拿到选区，又不会把聊天记录编辑坏。
struct ReadOnlyText<'a>(&'a str);

impl egui::TextBuffer for ReadOnlyText<'_> {
    fn is_mutable(&self) -> bool {
        false
    }
    fn as_str(&self) -> &str {
        self.0
    }
    fn insert_text(&mut self, _text: &str, _char_index: usize) -> usize {
        0
    }
    fn delete_char_range(&mut self, _char_range: std::ops::Range<usize>) {}
}

/// 远程密钥展示：每 8 位一组，方便口述/手抄；实际存储仍是 32 位连续 hex。
fn group_secret(key: &str) -> String {
    key.as_bytes()
        .chunks(8)
        .map(|c| String::from_utf8_lossy(c).to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

/// 从只读正文的 TextEdit 状态里取「当前选中的几个字」。
/// 选区的字符索引是**字符**不是字节，中文/emoji 也不会切坏。
fn selected_message_text(ctx: &egui::Context, id: egui::Id, text: &str) -> Option<String> {
    let st = egui::TextEdit::load_state(ctx, id)?;
    let range = st.cursor.char_range()?;
    let [a, b] = range.sorted();
    let (start, end) = (a.index.min(b.index), a.index.max(b.index));
    if end <= start {
        return None;
    }
    Some(text.chars().skip(start).take(end - start).collect())
}

/// TextEdit 有个默认行为：任意鼠标键在正文上按下，都会把选区收成一个光标（右键也收）。
/// 用户右键想复制选区时，选区早就没了。这里在右键按下的那一帧把刚才记下的选区放回去，
/// 右键菜单就能拿到用户真正选中的那段文字。
fn keep_selection_on_right_click(
    ctx: &egui::Context,
    id: egui::Id,
    before: Option<egui::text::CCursorRange>,
    response: &egui::Response,
    secondary_pressed: bool,
) {
    if !secondary_pressed || !response.contains_pointer() {
        return;
    }
    let Some(range) = before else { return };
    let mut st = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    st.cursor.set_char_range(Some(range));
    egui::TextEdit::store_state(ctx, id, st);
}

/// 从正文里挑出 http(s) 链接，返回 (起始字符, 结束字符, URL)。
/// 句末顺手带进来的中文标点、右括号不算链接的一部分。
fn link_spans(text: &str) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    let mut byte = 0usize;
    while byte < text.len() {
        let rest = &text[byte..];
        let idx = match (rest.find("http://"), rest.find("https://")) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => break,
        };
        let start = byte + idx;
        let mut end = start;
        for c in text[start..].chars() {
            if c.is_whitespace()
                || matches!(
                    c,
                    '"' | '\'' | '<' | '>' | '`' | '，' | '。' | '；' | '！' | '？' | '、'
                        | '）' | '】' | '》' | '”' | '’'
                )
            {
                break;
            }
            end += c.len_utf8();
        }
        let mut url = &text[start..end];
        while let Some(c) = url.chars().last() {
            let trim = matches!(
                c,
                '，' | '。' | '；' | '：' | '！' | '？' | '、' | '）' | '】' | '》' | '”' | '’'
                    | ',' | '.' | ';' | ':' | '!' | '?' | ')' | ']' | '}'
            );
            if !trim {
                break;
            }
            url = &url[..url.len() - c.len_utf8()];
        }
        if url.len() > "https://".len() {
            let start_char = text[..start].chars().count();
            let end_char = start_char + url.chars().count();
            out.push((start_char, end_char, url.to_string()));
        }
        // 至少越过这次匹配的开头，避免零长度匹配把循环卡死
        byte = start + url.len().max(1);
    }
    out
}

/// 链接在 Galley 里可能跨行：按行切出屏幕坐标矩形，用来画下划线、判断悬停和点击。
fn link_rects(
    galley: &egui::Galley,
    origin: egui::Pos2,
    start: usize,
    end: usize,
) -> Vec<egui::Rect> {
    let mut out = Vec::new();
    let mut row_start = 0usize;
    for row in &galley.rows {
        let n = row.char_count_excluding_newline();
        let lo = start.max(row_start);
        let hi = end.min(row_start + n);
        if lo < hi {
            let x0 = row.x_offset(lo - row_start);
            let x1 = row.x_offset(hi - row_start);
            out.push(egui::Rect::from_min_max(
                egui::pos2(origin.x + x0, origin.y + row.min_y()),
                egui::pos2(origin.x + x1, origin.y + row.max_y()),
            ));
        }
        row_start += row.char_count_including_newline();
    }
    out
}

/// 桌面端右键解压的结果（解压在线程里做，别卡界面）。
enum ExtractEvent {
    Done { files: usize, dirs: usize, bytes: u64, dest: String, name: String },
    NeedPassword,
    Failed(String),
}

pub struct Preview {
    pub path: std::path::PathBuf,
    pub name: String,
    pub kind: String,
    pub tex: Option<egui::TextureHandle>,
    pub audio: Option<crate::preview::AudioHandle>,
    pub err: Option<String>,
    pub size: u64,
    pub img_size: (u32, u32),
    pub zoom: f32,
    pub pan: egui::Vec2,
    pub volume: f32,
    pub video: Option<crate::video::VideoPlayer>,
    pub video_tex: Option<egui::TextureHandle>,
    pub video_size: (u32, u32),
    /// 上一次看到的视频帧序号，以及「连续多久没有新帧」的重绘计数。
    /// 画面停住只说明解码没跟上，不能据此判片尾（以前就是这么误判的）。
    pub frame_seq: u64,
    pub frame_idle: u32,
    /// 首次显示时把独立窗口提到最前（只做一次，避免抢焦点）
    pub raised: bool,
}

/// 待下发的文件选择：确认设备后交给后台线程展开目录（几万项不能卡界面）。
#[derive(Clone)]
struct PushAsk {
    paths: Vec<String>,
    title: String,
    /// 选择里是否包含文件夹（弹窗里提示「文件夹会自动展开，不打包」）
    has_dir: bool,
}

/// 「旧版消息」会话：升级前没有 device_id 的老消息，单独一栏，不塞进任何设备的聊天框。
const LEGACY_CHAT: &str = "__legacy__";

/// 聊天流里的一条：普通消息，或一次「下载到设备」的传输卡片（按时间混排）。
enum ChatItem {
    Msg(Message),
    Push(serde_json::Value),
}

/// 修改远程控制权限前要验证的「待办」：界面密码开启时不能直接改。
#[derive(Clone)]
enum RemoteAsk {
    /// 单台已配对设备：允许/禁止远程控制
    Device { token_hash: String, name: String, allow: bool },
    /// 单台已配对设备：允许/禁止共享电脑声音
    Audio { token_hash: String, name: String, allow: bool },
    /// 远程桌面总开关
    Global(bool),
}

pub struct Ui {
    st: Arc<AppState>,
    tab: Tab,
    /// 设置页当前卡片导航的子页
    set_page: SetPage,
    /// 安全页 / 设备页 / 穿透页的顶部卡片分组
    sec_page: SecPage,
    dev_page: DevPage,
    tun_page: TunPage,
    svc_page: SvcPage,
    ng_page: NgPage,
    /// 概览「手机配对」是否显示配对码和二维码（默认显示；隐藏时什么都不露）
    show_pair_info: bool,
    /// 服务 → frp 连接页的筛选：all = 全部；其他值 = 某个自定义服务名称
    frp_filter: String,
    /// 界面密码锁：当前窗口是否锁定、输入和错误
    ui_locked: bool,
    lock_pw: String,
    lock_err: String,
    lock_tries: u32,
    lock_focus: bool,
    /// 用于识别「最小化 → 恢复」：每次重新打开都要重新输密码
    was_minimized: bool,
    /// 设置页密码表单
    lock_old_pw: String,
    lock_new_pw: String,
    lock_new_pw2: String,
    lock_msg: Option<(bool, String)>,
    /// 设置页管理员/快捷方式操作结果
    admin_msg: Option<(bool, String)>,
    /// 设置页「服务器」保存结果
    server_msg: Option<(bool, String)>,
    admin_rx: Option<std::sync::mpsc::Receiver<(bool, String)>>,
    qr: Option<(String, egui::TextureHandle)>,
    /// 侧栏头像（纳西妲立绘）：首帧加载一次，之后复用纹理
    avatar: Option<egui::TextureHandle>,
    input: String,
    devs: Vec<Device>,
    dev_ver: u64,
    /// 正在编辑备注的设备：`(token_hash, 输入缓冲)`。
    /// 点「改备注」才进入编辑态，点「保存/取消」或按回车离开；
    /// 不这么做的话每敲一个字就得刷新一次设备列表，输入框会被重建、光标乱跳。
    dev_remark: Option<(String, String)>,
    /// 备注保存结果提示（token_hash, 是否成功, 文案），内联显示在对应设备卡片里。
    dev_name_msg: Option<(String, bool, String)>,
    /// 条款页的错误提示（同意状态没写进配置文件时显示，否则用户只看到按钮没反应）。
    terms_err: String,
    msgs: Vec<Message>,
    msg_len: usize,
    /// 新消息/自己发言后强制把消息列表滚到底；下一帧消费掉
    chat_scroll_bottom: bool,
    /// 侧栏「消息」上的未读数（来消息时不动页面也能看到）。
    unread: usize,
    /// 消息页当前选中的会话：设备 token_hash；旧版散消息用 [`LEGACY_CHAT`]。
    chat_dev: String,
    /// 每台设备已读到的最大消息 id：每台手机一个聊天框，未读也按会话分开算。
    read_by_dev: std::collections::HashMap<String, u64>,
    /// 「下载到设备」任务缓存（聊天框 / 设备页共用；按 push_ver 刷新）
    push_jobs: Vec<serde_json::Value>,
    push_ver_seen: u64,
    file_path: String,
    entries: Vec<fsops::Entry>,
    file_view: FileView,
    /// 目录排序：新旧（默认）/ 大小 / 名称
    sort: fsops::SortMode,
    selecting: bool,
    selected: BTreeSet<String>,
    file_dirty: bool,
    /// 设置页「导出运行日志」的结果提示：(是否成功, 文案)
    log_export: Option<(bool, String)>,
    /// 意见反馈里点击邮箱后的「已复制」提示
    feedback_msg: Option<String>,
    /// 当前打开的配置教程窗口（IPv6 DDNS / frp / Nginx 反代）
    guide: Option<GuideKind>,
    edit_port: String,
    edit_name: String,
    edit_root: String,
    edit_allow: bool,
    /// 更新配置副本（主程序管理；检查/下载由 httpcore-updater.exe 子进程执行）
    update_mirror: String,
    /// 最近一次检查/更新结果：(成功, 文案)
    update_msg: Option<(bool, String)>,
    update_check_rx: Option<std::sync::mpsc::Receiver<Result<crate::update::UpdateCheck, String>>>,
    update_install_rx: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    update_checking: bool,
    update_installing: bool,
    /// 最近一次成功检查到的发布信息
    update_latest: Option<crate::update::UpdateCheck>,
    /// 发现新版本时自动弹出的更新选项
    update_popup: Option<crate::update::UpdateCheck>,
    /// 本次会话里用户点过「暂不更新」的版本（同一版本不反复弹窗）
    update_dismissed_version: String,
    /// 本次启动是否已经做过启动检查
    update_startup_checked: bool,
    /// 「关于」页 / 条款写出失败提示：(成功, 文案)
    about_msg: Option<(bool, String)>,
    tray: Option<crate::tray::TrayState>,
    quit: bool,
    hidden: bool,
    /// 自启后台模式：首帧再强制收一次托盘。
    /// 只靠 ViewportBuilder::with_visible(false)，在某些 eframe/winit 组合下
    /// 窗口仍会显示一次；这里用和「关闭窗口收托盘」完全相同的 Win32 路径兜底。
    start_hidden_pending: bool,
    category: String,
    cat_entries: Vec<fsops::Entry>,
    cat_loading: bool,
    cat_rx: Option<std::sync::mpsc::Receiver<Vec<fsops::Entry>>>,
    cat_scan_key: String,
    search_query: String,
    search_entries: Vec<fsops::Entry>,
    search_key: String,
    search_rx: Option<std::sync::mpsc::Receiver<Vec<fsops::Entry>>>,
    search_loading: bool,
    dir_rx: Option<std::sync::mpsc::Receiver<Result<Vec<fsops::Entry>, String>>>,
    dir_loading: bool,
    dir_key: String,
    dir_err: Option<String>,
    extract_rx: Option<std::sync::mpsc::Receiver<ExtractEvent>>,
    extract_ask: bool,
    extract_pw: String,
    extract_pending: Option<(std::path::PathBuf, std::path::PathBuf, String)>,
    pending: Vec<crate::state::PendingPair>,
    confirm_clear: bool,
    sec_confirm_pair: bool,
    /// 客户端准入（严格签名）
    sec_require_sig: bool,
    /// 穿透页本地编辑副本（点「保存并应用」才写配置）
    tun: config::TunnelCfg,
    tun_msg: Option<(bool, String)>,
    /// frp 页「高级设置」是否展开（纯展示状态，不进配置）
    frp_adv: bool,
    /// 每条 frp 连接是否展开（默认折叠：只显示状态和公网地址）
    frp_open: Vec<bool>,
    /// 每条 frp 连接的公网地址是否明文显示（默认打码，截图/录屏不泄露入口）
    frp_show_url: Vec<bool>,
    /// 最近一次检测到的 IPv6 候选（UI 展示，不参与判断）
    tun_ipv6: Vec<crate::ipv6::Candidate>,
    /// 进入穿透页时自动检测一次 IPv6（只做一次）
    tun_auto_detected: bool,
    /// 本机服务端口放行 / 防火墙接管：本地编辑副本（点保存才写配置）
    svc: config::LocalServicesCfg,
    svc_msg: Option<(bool, String)>,
    /// 额外放行端口的编辑文本（逗号分隔，保存时解析）
    svc_allow_text: String,
    /// Nginx 反代（测试）：本地编辑副本（点保存才写配置）
    nginx_cfg: config::NginxCfg,
    nginx_msg: Option<(bool, String)>,
    /// 后台 apply 线程的完成检测：点击时记下状态时间戳，状态更新后把提示从
    /// 「正在应用」换成最终结果（否则幂等/快速完成时提示会永远停在半路）。
    nginx_apply_pending: bool,
    nginx_apply_base_ms: i64,
    nginx_apply_base_rev: u64,
    /// 服务 → 远程桌面：本地编辑副本（点保存才写配置）
    remote_cfg: config::RemoteCfg,
    remote_cfg_dirty: bool,
    /// 远程桌面会话（轮询会话表版本号刷新）
    remote_sessions: Vec<crate::remote::SessionInfo>,
    remote_ver: u64,
    /// 待验证界面密码的远程权限修改
    remote_ask: Option<RemoteAsk>,
    remote_pw: String,
    remote_pw_err: String,
    remote_pw_focus: bool,
    remote_msg: Option<(bool, String)>,
    /// 概览页「连接地址」是否显示明文（默认隐藏，点小眼睛才显示）
    show_lan_addr: bool,
    /// 概览页「远程地址」是否显示明文（默认隐藏）
    show_remote_addr: bool,
    /// 安全页「远程访问密钥」是否显示明文（默认隐藏）
    show_remote_key: bool,
    /// 证书导入：文件路径与结果提示
    cert_cert: String,
    cert_key: String,
    cert_msg: Option<(bool, String)>,
    /// frp 每条连接的证书导入：目标连接 id + 两个文件路径 + 结果提示
    frp_cert_target: String,
    frp_cert_cert: String,
    frp_cert_key: String,
    frp_cert_msg: Option<(bool, String)>,
    /// 没有文件时直接粘贴 PEM 文本导入
    frp_cert_paste: bool,
    frp_cert_pem: String,
    frp_cert_key_pem: String,
    fs_ver: u64,
    open_cooldown: Option<std::time::Instant>,
    confirm_revoke: Option<Device>,
    confirm_rename: Option<(String, String)>,
    rename_text: String,
    confirm_delete: Option<DeleteConfirm>,
    props: Option<Props>,
    preview: Option<Preview>,
    auto_preview: Option<std::path::PathBuf>,
    icon_applied: bool,
    /// 「下载到设备」：待选择的文件 + 目标设备（可多选，一起发送）+ 后台展开结果
    push_ask: Option<PushAsk>,
    push_devs: Vec<String>,
    push_rx: Option<std::sync::mpsc::Receiver<Result<Vec<crate::db::PushJob>, String>>>,
    push_busy: bool,
    /// 「等待手机同意接收」弹窗里被用户点「收起」的任务 id（不再自动弹）。
    push_consent_dismissed: std::collections::HashSet<u64>,
    /// 已闪过任务栏的待配对请求 id：同一个请求只闪一次。
    pending_flash: String,
    /// 已闪过任务栏的待手机同意任务 id。
    push_consent_flash: u64,
}

/// 供 Win32 消息钩子（WM_DROPFILES）叫醒 egui 重绘。
static UI_CTX: std::sync::OnceLock<egui::Context> = std::sync::OnceLock::new();

pub fn request_ui_repaint() {
    if let Some(ctx) = UI_CTX.get() {
        ctx.request_repaint();
    }
}

pub fn run(st: Arc<AppState>, start_hidden: bool) -> anyhow::Result<()> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1180.0, 780.0])
        .with_min_inner_size([980.0, 640.0])
        .with_decorations(false)
        .with_visible(!start_hidden)
        .with_title("HTTPcore");
    // Windows 上改用原生 WM_DROPFILES 钩子（见 win::ensure_file_drop_hook）：
    // 关闭 winit 的 OLE 拖放，避免提权时被 UIPI 拦截，也避免普通权限下重复收到事件。
    #[cfg(target_os = "windows")]
    {
        viewport = viewport.with_drag_and_drop(false);
    }
    // 任务栏 / Alt+Tab 图标必须给窗口设置（winit 会发 WM_SETICON）。
    // 只把图标编进 exe 资源是不够的：Windows 的任务栏图标缓存会一直用旧图标。
    if let Some((rgba, w, h)) = crate::icon::rgba(256) {
        viewport = viewport.with_icon(std::sync::Arc::new(egui::IconData { rgba, width: w, height: h }));
    }
    let opts = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "HTTPcore",
        opts,
        Box::new(move |cc| {
            install_style(&cc.egui_ctx);
            Ok(Box::new(Ui::new(st, start_hidden)))
        }),
    )
    .map_err(|e| anyhow::anyhow!("界面启动失败: {e}"))
}

fn install_style(ctx: &egui::Context) {
    // 字体：中文 simhei → msyh；标题用 Georgia（衬线）
    let mut fonts = egui::FontDefinitions::default();
    let mut have_cjk = false;
    for p in [
        "C:/Windows/Fonts/simhei.ttf",
        "C:/Windows/Fonts/msyh.ttc",
        "C:/Windows/Fonts/msyhbd.ttc",
    ] {
        if let Ok(bytes) = std::fs::read(p) {
            fonts.font_data.insert("cjk".to_owned(), Arc::new(egui::FontData::from_owned(bytes)));
            if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                f.insert(0, "cjk".to_owned());
            }
            if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
                f.push("cjk".to_owned());
            }
            have_cjk = true;
            break;
        }
    }
    let mut display: Vec<String> = Vec::new();
    for p in ["C:/Windows/Fonts/georgia.ttf", "C:/Windows/Fonts/georgiab.ttf"] {
        if let Ok(bytes) = std::fs::read(p) {
            fonts
                .font_data
                .insert("display_latin".to_owned(), Arc::new(egui::FontData::from_owned(bytes)));
            display.push("display_latin".to_owned());
            break;
        }
    }
    if have_cjk {
        display.push("cjk".to_owned());
    }
    if display.is_empty() {
        display = fonts
            .families
            .get(&egui::FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();
    }
    fonts.families.insert(egui::FontFamily::Name("display".into()), display);
    ctx.set_fonts(fonts);

    let mut visuals = egui::Visuals::light();
    visuals.panel_fill = egui::Color32::TRANSPARENT;
    visuals.window_fill = CARD;
    visuals.extreme_bg_color = egui::Color32::from_rgb(250, 253, 248);
    visuals.faint_bg_color = egui::Color32::from_rgb(244, 250, 240);
    visuals.selection.bg_fill = ACCENT;
    visuals.hyperlink_color = ACCENT;
    visuals.override_text_color = Some(INFO);
    visuals.window_rounding = egui::Rounding::same(18.0);
    visuals.window_stroke = egui::Stroke::new(1.0, CARD_STROKE);
    visuals.window_shadow = egui::epaint::Shadow {
        offset: egui::vec2(0.0, 10.0),
        blur: 30.0,
        spread: 0.0,
        color: egui::Color32::from_black_alpha(30),
    };
    for wv in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
    ] {
        wv.rounding = egui::Rounding::same(9.0);
        wv.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(214, 231, 208));
        wv.fg_stroke = egui::Stroke::new(1.0, INFO);
    }
    // 面板/分组之间的分隔线走的是 noninteractive.bg_stroke，不显式覆盖就是
    // egui 默认的灰色（标题栏下面那条灰线），和整套淡绿米白配色不搭。
    visuals.widgets.noninteractive.bg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgb(214, 231, 208));
    visuals.widgets.inactive.weak_bg_fill = egui::Color32::from_rgb(246, 251, 242);
    visuals.widgets.hovered.weak_bg_fill = egui::Color32::from_rgb(235, 246, 229);
    visuals.widgets.active.weak_bg_fill = ACCENT;
    visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0, egui::Color32::WHITE);
    // egui 的弹窗标题栏用的是 widgets.open.weak_bg_fill，默认是灰色；
    // 不覆盖的话所有 Window 顶栏都是灰的，和整套淡绿配色割裂。
    visuals.widgets.open.weak_bg_fill = TITLE_BG;
    visuals.widgets.open.bg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgb(190, 218, 184));
    visuals.widgets.inactive.bg_fill = egui::Color32::WHITE;
    visuals.widgets.hovered.bg_fill = MINT;
    visuals.widgets.active.bg_fill = ACCENT;
    // 这套设计只有浅色一套：eframe/winit 会在第一帧按系统主题把 Context 切到
    // Light（默认 Context 是 Dark），只对「当前主题」set_visuals 的话，切换后
    // 会退回 egui 默认样式——标题栏下面那条分隔线又变回灰色、文字颜色也丢。
    // 所以显式固定浅色，并把同一个 Visuals 写进两个主题。
    ctx.set_theme(egui::ThemePreference::Light);
    ctx.set_visuals_of(egui::Theme::Light, visuals.clone());
    ctx.set_visuals_of(egui::Theme::Dark, visuals);

    ctx.all_styles_mut(|s| {
        s.spacing.scroll.bar_width = 7.0;
        s.spacing.scroll.bar_inner_margin = 2.0;
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
        s.animation_time = 0.3;
    });
}

/// 排查用：`HTTPCORE_UI_DUMP=1` 时把卡片 / 栏位的外框打到 stderr。
/// 布局类反馈（卡片太高、左右栏不齐）光看截图量不出来，打坐标最快。
fn ui_dump(tag: &str, r: egui::Rect) {
    if std::env::var_os("HTTPCORE_UI_DUMP").is_some() {
        eprintln!(
            "[ui-dump] {tag} x={:.1} y={:.1} w={:.1} h={:.1}",
            r.min.x,
            r.min.y,
            r.width(),
            r.height()
        );
    }
}

fn card_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(CARD)
        .stroke(egui::Stroke::new(1.0, CARD_STROKE))
        .rounding(egui::Rounding::same(18.0))
        .shadow(egui::epaint::Shadow {
            offset: egui::vec2(0.0, 6.0),
            blur: 18.0,
            spread: 0.0,
            color: egui::Color32::from_black_alpha(16),
        })
        .inner_margin(egui::Margin::symmetric(20.0, 16.0))
}

/// 带图标标题的卡片（参考 nahidacpp_rust 的 info_card）：
/// 标题左侧一个薄荷圆角小方块，比纯文字标题更好认。
fn section_card<R>(
    ui: &mut egui::Ui,
    icon: Icon,
    title: &str,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let out = card_frame()
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::hover());
                ui.painter().rect_filled(r, 8.0, MINT);
                crate::icons::paint(ui.painter(), r.shrink(5.5), icon, ACCENT_DEEP);
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(title)
                        .size(15.5)
                        .strong()
                        .color(INFO),
                );
            });
            ui.add_space(8.0);
            add(ui)
        });
    ui_dump(title, out.response.rect);
    out.inner
}

/// 标题行右侧的圆形问号按钮：点击打开对应的配置教程窗口。
fn help_qmark(ui: &mut egui::Ui, tip: &str) -> bool {
    let b = egui::Button::new(
        egui::RichText::new("?")
            .size(13.0)
            .strong()
            .color(ACCENT_DEEP),
    )
    .fill(MINT)
    .stroke(egui::Stroke::new(1.0, CARD_STROKE))
    .rounding(egui::Rounding::same(12.0));
    let r = ui
        .add_sized(egui::vec2(24.0, 24.0), b)
        .on_hover_text(tip);
    if r.hovered() || r.has_focus() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    r.clicked()
}

/// 与 [`section_card`] 相同，但标题行右侧多一个「?」教程按钮。
/// 返回 (卡片内容返回值, 是否点了问号)。
fn section_card_help<R>(
    ui: &mut egui::Ui,
    icon: Icon,
    title: &str,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> (R, bool) {
    let mut want_help = false;
    let out = card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::hover());
            ui.painter().rect_filled(r, 8.0, MINT);
            crate::icons::paint(ui.painter(), r.shrink(5.5), icon, ACCENT_DEEP);
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(title)
                    .size(15.5)
                    .strong()
                    .color(INFO),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                want_help = help_qmark(ui, "查看配置教程");
            });
        });
        ui.add_space(8.0);
        add(ui)
    });
    ui_dump(title, out.response.rect);
    (out.inner, want_help)
}

/// 意见反馈里的邮箱徽章：高亮显示，点击即可复制。
fn email_badge(ui: &mut egui::Ui, email: &str) -> egui::Response {
    let b = egui::Button::new(
        egui::RichText::new(email)
            .size(12.5)
            .strong()
            .color(ACCENT_DEEP),
    )
    .fill(MINT)
    .stroke(egui::Stroke::new(1.0, ACCENT))
    .rounding(egui::Rounding::same(8.0));
    let r = ui.add(b).on_hover_text("点击复制邮箱");
    if r.hovered() || r.has_focus() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    r
}

/// 可折叠卡片：标题行整行可点，右侧有明确的「展开 / 收起」按钮样式提示。
/// `id` 只需页内唯一（egui 会持久化折叠状态）；首次显示按 `default_open`。
/// 折叠后内容完全不渲染，少一屏说明文字，界面干净很多。
fn collapsible_card<R>(
    ui: &mut egui::Ui,
    icon: Icon,
    title: &str,
    id: &str,
    default_open: bool,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let state_id = ui.make_persistent_id(("hc_card", id));
    let mut state =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), state_id, default_open);
    let out = card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        let row = ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::hover());
            ui.painter().rect_filled(r, 8.0, MINT);
            crate::icons::paint(ui.painter(), r.shrink(5.5), icon, ACCENT_DEEP);
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(title)
                    .size(15.5)
                    .strong()
                    .color(INFO),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let hint = if state.is_open() { "收起" } else { "展开" };
                ui.label(egui::RichText::new(hint).size(11.5).color(ACCENT_DEEP));
                ui.add_space(4.0);
                let (cr, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                let c = cr.center();
                let col = ACCENT_DEEP;
                let stroke = egui::Stroke::new(1.8, col);
                if state.is_open() {
                    painter_chevron(ui.painter(), c, stroke, true);
                } else {
                    painter_chevron(ui.painter(), c, stroke, false);
                }
            });
        });
        let rect = row.response.rect;
        let resp = ui.interact(
            rect,
            ui.make_persistent_id(("hc_card_head", id)),
            egui::Sense::click(),
        );
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            state.toggle(ui);
        }
        state.store(ui.ctx());
        if state.is_open() {
            ui.add_space(8.0);
            Some(add(ui))
        } else {
            None
        }
    });
    ui_dump(title, out.response.rect);
    out.inner
}

/// 画一个小折叠箭头（上/下），不依赖字体里的三角字符。
fn painter_chevron(p: &egui::Painter, c: egui::Pos2, stroke: egui::Stroke, up: bool) {
    let w = 4.5;
    let h = 2.5;
    if up {
        p.line_segment([egui::pos2(c.x - w, c.y + h), egui::pos2(c.x, c.y - h)], stroke);
        p.line_segment([egui::pos2(c.x, c.y - h), egui::pos2(c.x + w, c.y + h)], stroke);
    } else {
        p.line_segment([egui::pos2(c.x - w, c.y - h), egui::pos2(c.x, c.y + h)], stroke);
        p.line_segment([egui::pos2(c.x, c.y + h), egui::pos2(c.x + w, c.y - h)], stroke);
    }
}

/// 自定义复选框：白底/草绿描边，选中实色 + 白勾（参考 nahidacpp_rust）。
/// 返回 true = 这次点击改变了值。
/// 侧栏导航的高度分配：返回 (是否显示底部装饰文案, 导航区高度, 单个按钮高度)。
///
/// 8 个 44pt 按钮 + 间距一共 408pt；窗口拖到最小时侧栏只剩 340pt 左右，
/// 以前最后一个「设置」会被窗口底边裁掉一半、还和底部两行文案叠在一起。
/// 这里先让掉装饰文案，再把按钮按剩余高度压扁（最低 34pt），仍然不够才滚动。
fn sidebar_metrics(avail_h: f32, gap: f32) -> (bool, f32, f32) {
    const NAV_ITEMS: f32 = 8.0;
    const NAV_H: f32 = 44.0;
    const FOOTER_H: f32 = 52.0;
    let needed = NAV_ITEMS * NAV_H + (NAV_ITEMS - 1.0) * gap;
    let show_footer = avail_h >= needed + FOOTER_H + 8.0;
    let nav_h = (avail_h - if show_footer { FOOTER_H } else { 0.0 }).max(120.0);
    let btn_h = ((nav_h - (NAV_ITEMS - 1.0) * gap) / NAV_ITEMS).clamp(34.0, NAV_H);
    (show_footer, nav_h, btn_h)
}

fn themed_checkbox(ui: &mut egui::Ui, checked: &mut bool, text: &str) -> bool {
    let inner = ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::hover());
        ui.add_space(6.0);
        ui.label(egui::RichText::new(text).size(13.0).color(INFO));
        rect
    });
    let box_rect = inner.inner;
    // `next_auto_id()` 只是“看一眼”下一个 id，不会让自增号前进；不手动跳过的话，
    // 紧接着创建的下一个控件会拿到同一个 id，把方框的交互矩形顶到它自己身上
    // （通常就在复选框下面），于是「点方框没反应、要往下挪一点才能勾上」。
    let id = ui.next_auto_id();
    ui.skip_ahead_auto_ids(1);
    let resp = ui.interact(inner.response.rect, id, egui::Sense::click());
    
    let hovered = resp.hovered();
    let painter = ui.painter();
    if *checked {
        painter.rect(box_rect, 5.0, ACCENT, egui::Stroke::NONE);
        let p0 = egui::pos2(box_rect.left() + 4.0, box_rect.center().y + 1.0);
        let p1 = egui::pos2(box_rect.left() + 7.5, box_rect.center().y + 4.5);
        let p2 = egui::pos2(box_rect.right() - 3.5, box_rect.top() + 3.5);
        let stroke = egui::Stroke::new(2.0, egui::Color32::WHITE);
        painter.line_segment([p0, p1], stroke);
        painter.line_segment([p1, p2], stroke);
    } else {
        painter.rect(
            box_rect,
            5.0,
            egui::Color32::WHITE,
            egui::Stroke::new(
                if hovered { 2.0 } else { 1.5 },
                if hovered {
                    ACCENT
                } else {
                    egui::Color32::from_rgb(190, 214, 182)
                },
            ),
        );
    }
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.clicked() {
        *checked = !*checked;
        true
    } else {
        false
    }
}

/// 圆角白底输入框：统一 10px 圆角、内边距与悬停描边，替代裸 TextEdit。
fn text_input(
    ui: &mut egui::Ui,
    text: &mut String,
    width: f32,
    hint: &str,
) -> egui::Response {
    let height = 34.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width.max(60.0), height), egui::Sense::hover());
    let hovered = ui.rect_contains_pointer(rect);
    ui.painter().rect(
        rect,
        10.0,
        egui::Color32::WHITE,
        egui::Stroke::new(
            1.0,
            if hovered {
                egui::Color32::from_rgb(168, 198, 158)
            } else {
                egui::Color32::from_rgb(206, 224, 199)
            },
        ),
    );
    let inner = rect.shrink2(egui::vec2(10.0, 6.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.add_sized(
        [inner.width(), inner.height()],
        egui::TextEdit::singleline(text)
            .frame(false)
            .margin(egui::Margin::ZERO)
            .hint_text(hint),
    )
}

/// 同 [`text_input`]，但内容按密码显示（Token / 密钥用）。
fn password_input(
    ui: &mut egui::Ui,
    text: &mut String,
    width: f32,
    hint: &str,
) -> egui::Response {
    let height = 34.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width.max(60.0), height), egui::Sense::hover());
    let hovered = ui.rect_contains_pointer(rect);
    ui.painter().rect(
        rect,
        10.0,
        egui::Color32::WHITE,
        egui::Stroke::new(
            1.0,
            if hovered {
                egui::Color32::from_rgb(168, 198, 158)
            } else {
                egui::Color32::from_rgb(206, 224, 199)
            },
        ),
    );
    let inner = rect.shrink2(egui::vec2(10.0, 6.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.add_sized(
        [inner.width(), inner.height()],
        egui::TextEdit::singleline(text)
            .password(true)
            .frame(false)
            .margin(egui::Margin::ZERO)
            .hint_text(hint),
    )
}

/// 同 [`text_input`]，但多行（粘贴 PEM 证书/私钥用）。
fn text_area(
    ui: &mut egui::Ui,
    text: &mut String,
    width: f32,
    rows: usize,
    hint: &str,
) -> egui::Response {
    let height = 18.0 * rows.max(2) as f32 + 22.0;
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(width.max(120.0), height), egui::Sense::hover());
    let hovered = ui.rect_contains_pointer(rect);
    ui.painter().rect(
        rect,
        10.0,
        egui::Color32::WHITE,
        egui::Stroke::new(
            1.0,
            if hovered {
                egui::Color32::from_rgb(168, 198, 158)
            } else {
                egui::Color32::from_rgb(206, 224, 199)
            },
        ),
    );
    let inner = rect.shrink2(egui::vec2(10.0, 6.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.add_sized(
        [inner.width(), inner.height()],
        egui::TextEdit::multiline(text)
            .frame(false)
            .margin(egui::Margin::ZERO)
            .desired_rows(rows)
            .hint_text(hint),
    )
}

fn flat_card() -> egui::Frame {
    egui::Frame::none()
        .fill(ROW)
        .stroke(egui::Stroke::new(1.0, CARD_STROKE))
        .rounding(egui::Rounding::same(12.0))
        .inner_margin(egui::Margin::symmetric(14.0, 10.0))
}

/// frp 页展示的最终访问地址（真正可达还取决于 frps 的 vhost 配置和面板域名解析）。
/// 只在 UI 单测里直接用；正式渲染统一走 [`crate::tunnel::frp_public_url`]。
#[cfg(test)]
fn frp_access_url(f: &config::FrpCfg, t: &config::FrpTunnel, default_port: u16) -> Option<String> {
    crate::tunnel::frp_public_url(f, t, default_port)
}

/// 穿透总览两张通道卡并排的最小可用宽度。
///
/// 之前用 700：主窗口还没到最小宽度时每列只有 340 左右，DDNS 域名 / frp 地址
/// 这类不可断行的 pill 会把所在卡片撑宽，右侧卡片就被顶得和它重叠。
/// 现在只有真正宽屏才并排，且卡片内的长地址先做中间省略。
const OVERVIEW_TWO_COLUMN_MIN_WIDTH: f32 = 1100.0;

fn overview_two_columns(available_width: f32) -> bool {
    available_width >= OVERVIEW_TWO_COLUMN_MIN_WIDTH
}

/// 卡片里给长域名 / 长地址做中间省略，避免单个不可换行的 pill 超出卡片宽度。
fn shorten_pill_text(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars {
        return s.to_string();
    }
    if max_chars <= 3 {
        return chars.into_iter().take(max_chars).collect();
    }
    let head = (max_chars - 1) / 2;
    let tail = max_chars - 1 - head;
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(chars[chars.len() - tail..].iter());
    out
}

/// 结算 Nginx「正在应用」提示：后台线程写入状态（rev 变化）后换成最终结果；
/// 超过 30 秒仍无变化则提示用户查看上方状态，避免永久停在进行中。
/// 条款阅读窗口尺寸：始终是居中的独立窗口，不铺满主窗口（宽约占 72%、高约占 66%）。
fn terms_window_size(screen_w: f32, screen_h: f32) -> (f32, f32) {
    (
        (screen_w * 0.72).clamp(440.0, 820.0),
        (screen_h * 0.66).clamp(340.0, 540.0),
    )
}

fn settle_nginx_apply_ui(
    pending: &mut bool,
    base_rev: u64,
    base_ms: i64,
    st: &crate::nginx::NginxStatus,
    msg: &mut Option<(bool, String)>,
) {
    if !*pending {
        return;
    }
    if st.rev != base_rev {
        *pending = false;
        let ok = st.error.is_empty();
        let text = if ok {
            if st.message.is_empty() {
                "Nginx 配置已应用".to_string()
            } else {
                st.message.clone()
            }
        } else {
            format!("应用失败：{}", st.error)
        };
        *msg = Some((ok, text));
    } else if crate::state::now_ms() - base_ms > 30_000 {
        *pending = false;
        *msg = Some((
            false,
            "应用耗时较长，请查看上方 Nginx 状态，必要时点「重新应用 / 重启 Nginx」重试".into(),
        ));
    }
}

/// 给新 Nginx 路径规则挑一个不重复的路径（默认从 `/api` 开始）。
fn next_nginx_path(rules: &[config::NginxRule]) -> String {
    let used: Vec<String> = rules
        .iter()
        .map(|r| r.path.trim().to_ascii_lowercase())
        .collect();
    if !used.iter().any(|p| p == "/api") {
        return "/api".to_string();
    }
    for i in 2..=999u16 {
        let p = format!("/api{i}");
        if !used.iter().any(|x| x == &p) {
            return p;
        }
    }
    format!("/api{}", rules.len() + 1)
}

/// 给新 frp 连接挑一个不重复的名称（frps 上同名代理会互相顶掉）。
fn next_frp_name(tunnels: &[config::FrpTunnel]) -> String {
    let used: Vec<String> = tunnels
        .iter()
        .map(|t| {
            let n = t.name.trim();
            if n.is_empty() { "httpcore".to_string() } else { n.to_string() }
        })
        .collect();
    if !used.iter().any(|n| n.eq_ignore_ascii_case("httpcore")) {
        return "httpcore".to_string();
    }
    for i in 2..=999u16 {
        let name = format!("httpcore-{i}");
        if !used.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            return name;
        }
    }
    format!("httpcore-{}", tunnels.len() + 1)
}

/// 隧道类型的下拉显示文字（与配置值分开，避免把中文写进配置文件）。
fn frp_type_text(t: &str) -> &'static str {
    match t.trim().to_ascii_lowercase().as_str() {
        "udp" => "udp（UDP 服务）",
        "http" => "http（本地明文 HTTP）",
        "https" => "https（按域名转发 TLS）",
        "stcp" => "stcp（私密 TCP，需 visitor）",
        "xtcp" => "xtcp（P2P TCP，需 visitor）",
        _ => "tcp（任意 TCP 透传）",
    }
}

/// frp 连接表单的一行：当前类型用不到的字段置灰并说明「仅 XX」。
///
/// 服务商面板（MC5173 等）的做法是把所有字段都列出来、用提示文字标限制；
/// 这里保持一致，避免用户"填了却不生效"还找不到原因。
fn frp_field_row(
    ui: &mut egui::Ui,
    label: &str,
    applies: bool,
    hint: &str,
    add: impl FnOnce(&mut egui::Ui),
) {
    ui.label(egui::RichText::new(label).color(if applies { MUTED } else { FAINT }));
    ui.horizontal_wrapped(|ui| {
        ui.add_enabled_ui(applies, add);
        if !hint.is_empty() {
            ui.label(egui::RichText::new(hint).size(10.0).color(FAINT));
        }
    });
    ui.end_row();
}

/// 一行「说明文字 + 右对齐按钮」：按钮先占位、文字在剩余宽度里换行。
///
/// 之前用的是 `horizontal` + 内嵌 `right_to_left`，窄卡片里说明文字不换行、
/// 按钮又按剩余宽度贴右，两边的矩形直接叠在一起（用户反馈「隐藏按钮和文字重叠」）。
/// 现在整行走 right_to_left：按钮先落地，文字拿到剩余宽度并自动换行。
/// 返回 (文字矩形, 按钮矩形, 是否点击) —— 矩形给布局单测用。
fn hint_with_toggle(
    ui: &mut egui::Ui,
    text: &str,
    btn: &str,
    color: egui::Color32,
) -> (egui::Rect, egui::Rect, bool) {
    let mut text_rect = egui::Rect::NOTHING;
    let mut btn_rect = egui::Rect::NOTHING;
    let mut clicked = false;
    // 这一行必须自己限定成「一行高」：直接 `ui.with_layout` 会按父级剩余空间分配，
    // 在竖直布局里会把整列剩余高度全吃掉——概览左侧「手机配对」卡片因此被撑到
    // 847px，配对码和二维码被顶到窗口外（用户反馈「卡片太高、左边不正常」）。
    // 用 allocate_ui 给一个最小行高，内容真换行时仍然会向下长，不会被裁掉。
    let row_h = ui.spacing().interact_size.y.max(24.0);
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), row_h),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            let b = ghost_btn(ui, btn, color);
            btn_rect = b.rect;
            clicked = b.clicked();
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let t = ui.add(
                    egui::Label::new(egui::RichText::new(text).size(12.0).color(MUTED)).wrap(),
                );
                text_rect = t.rect;
            });
        },
    );
    (text_rect, btn_rect, clicked)
}

/// 秒数转人话：39 秒 / 12 分钟 / 10 小时 / 3 天。
/// 之前直接拿秒数拼「39370 秒前」，用户根本读不出这是多久。
fn fmt_secs(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs} 秒"),
        60..=3599 => format!("{} 分钟", secs / 60),
        3600..=86_399 => format!("{} 小时", secs / 3600),
        _ => format!("{} 天", secs / 86_400),
    }
}

/// 毫秒时间戳 → 「多久以前」。
fn fmt_ago(ms: i64) -> String {
    let secs = ((crate::tunnel::now_ms() - ms).max(0) / 1000) as u64;
    fmt_secs(secs)
}

/// DDNS 没在跑的原因：界面要说清楚，而不是只丢一串「0 秒、0 成功」。
fn ddns_off_reason(status: &crate::tunnel::TunnelStatus) -> &'static str {
    if !status.enabled {
        "穿透总开关关着；到「穿透」总览打开并保存后生效"
    } else {
        "DDNS 开关没开，或域名 / Token 没填全"
    }
}

/// 当前实际监听的端口：改端口后、重启前配置里已是新端口，但监听/发现仍用旧端口。
fn active_listen_port(st: &AppState, cfg: &config::Config) -> u16 {
    let b = st.bound_port.load(std::sync::atomic::Ordering::SeqCst);
    if b != 0 { b } else { cfg.port }
}

/// 优先打开随包的 `frp/README.txt`（与 frpc.exe 同目录）；找不到再退回官方文档。
fn open_frp_help(frpc: &Option<std::path::PathBuf>) {
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Some(exe) = frpc {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("README.txt"));
        }
    }
    candidates.push(crate::config::app_dir().join("frp").join("README.txt"));
    candidates.push(crate::config::data_dir().join("frp").join("README.txt"));
    for p in candidates {
        if p.is_file() {
            crate::win::open_path(p.to_string_lossy().to_string());
            return;
        }
    }
    crate::win::open_path("https://gofrp.org/zh-cn/docs/");
}

/// 状态标签：小号、浅底、细描边、不长得像按钮（按钮统一有实底/描边和手型光标）。
/// `dot` 有颜色 = 状态（运行/警告/错误）；`None` = 中性信息（端口、数量等）。
fn pill(ui: &mut egui::Ui, dot: Option<egui::Color32>, text: &str) {
    egui::Frame::none()
        .fill(egui::Color32::from_rgb(245, 250, 242))
        .stroke(egui::Stroke::new(1.0, DIVIDER))
        .rounding(egui::Rounding::same(6.0))
        .inner_margin(egui::Margin::symmetric(8.0, 3.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                if let Some(c) = dot {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(6.0, 6.0), egui::Sense::hover());
                    ui.painter().circle_filled(r.center(), 3.0, c);
                }
                let fg = if dot.is_some() { INFO } else { MUTED };
                ui.label(egui::RichText::new(text).size(11.5).color(fg));
            });
        });
}

/// 薄荷底提示条：不是错误，但“不知道下一步看哪里”时先看它。
fn mint_note(ui: &mut egui::Ui, text: &str) {
    egui::Frame::none()
        .fill(MINT)
        .stroke(egui::Stroke::new(1.0, CARD_STROKE))
        .rounding(egui::Rounding::same(10.0))
        .inner_margin(egui::Margin::symmetric(12.0, 8.0))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(15.0, 15.0), egui::Sense::hover());
                crate::icons::paint(ui.painter(), r, Icon::Sprout, ACCENT_DEEP);
                ui.label(
                    egui::RichText::new(text)
                        .size(12.5)
                        .strong()
                        .color(ACCENT_DEEP),
                );
            });
        });
}

/// 橙色提示条：比普通说明文字更大、更粗，前面带 ⚠ 和浅橙底，扫一眼就能看到。
///
/// 用在所有「不改就可能配置错」的地方（端口转发/CGNAT、frpc 缺失、未保存的修改、
/// 没有 IPv6、旧版令牌等），不要再拿 11px 的 WARN 色小字糊过去。
fn warn_note(ui: &mut egui::Ui, text: &str) {
    egui::Frame::none()
        .fill(WARN_BG)
        .stroke(egui::Stroke::new(1.0, WARN_STROKE))
        .rounding(egui::Rounding::same(10.0))
        .inner_margin(egui::Margin::symmetric(12.0, 9.0))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("⚠").size(16.0).strong().color(WARN_DEEP));
                ui.label(egui::RichText::new(text).size(14.0).strong().color(WARN_DEEP));
            });
        });
}

/// 带「常态 / 悬停 / 按下」三态颜色的按钮。
///
/// 以前这些按钮都是 `.fill(固定色)`：egui 里 `frame_fill = fill.unwrap_or(状态色)`，
/// 一旦显式给了 fill，悬停就再也不会变色——透明底的 ghost 按钮更是连「这里能点」
/// 都看不出来。现在把所有状态色交给 egui 的 widgets 视觉，悬停自然有反馈，
/// 顺手把鼠标指针换成手型。
fn state_btn(
    ui: &mut egui::Ui,
    label: &str,
    color: egui::Color32,
    idle_fill: egui::Color32,
    hover_fill: egui::Color32,
    idle_stroke: egui::Stroke,
    hover_stroke: egui::Stroke,
    rounding: f32,
    size: Option<egui::Vec2>,
) -> egui::Response {
    // 临时改这一帧的状态色，加完按钮立刻还原（不能把状态色漏给后面的控件）。
    // 不用 ui.scope()：scope 会多一层布局分配，按钮的间距/换行可能跟原来不一样。
    let saved = ui.style().visuals.widgets.clone();
    {
        let w = &mut ui.style_mut().visuals.widgets;
        // expansion 不归零的话，悬停时按钮会微微撑大，整行布局跟着抖
        w.inactive.expansion = 0.0;
        w.hovered.expansion = 0.0;
        w.active.expansion = 0.0;
        w.inactive.weak_bg_fill = idle_fill;
        w.inactive.bg_stroke = idle_stroke;
        w.hovered.weak_bg_fill = hover_fill;
        w.hovered.bg_stroke = hover_stroke;
        w.active.weak_bg_fill = hover_fill;
        w.active.bg_stroke = hover_stroke;
    }
    let b = egui::Button::new(egui::RichText::new(label).size(12.0).color(color))
        .rounding(egui::Rounding::same(rounding));
    let r = match size {
        Some(sz) => ui.add_sized(sz, b),
        None => ui.add(b),
    };
    ui.style_mut().visuals.widgets = saved;
    if r.hovered() || r.has_focus() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    r
}

/// 薄荷底色块按钮（悬停会压深一档）
fn tool_btn(ui: &mut egui::Ui, label: &str) -> egui::Response {
    state_btn(
        ui,
        label,
        ACCENT_DEEP,
        MINT,
        egui::Color32::from_rgb(221, 236, 213),
        egui::Stroke::new(1.0, CARD_STROKE),
        egui::Stroke::new(1.0, egui::Color32::from_rgb(197, 219, 189)),
        9.0,
        None,
    )
}

fn primary_btn(ui: &mut egui::Ui, label: &str) -> egui::Response {
    state_btn(
        ui,
        label,
        egui::Color32::WHITE,
        ACCENT,
        ACCENT_DEEP,
        egui::Stroke::NONE,
        egui::Stroke::NONE,
        9.0,
        None,
    )
}

fn danger_btn(ui: &mut egui::Ui, label: &str) -> egui::Response {
    state_btn(
        ui,
        label,
        CRASHED,
        egui::Color32::from_rgb(253, 242, 242),
        egui::Color32::from_rgb(250, 231, 231),
        egui::Stroke::new(1.0, egui::Color32::from_rgb(246, 220, 220)),
        egui::Stroke::new(1.0, egui::Color32::from_rgb(238, 205, 205)),
        9.0,
        None,
    )
}

/// frp 动作条上的大按钮：比行内小按钮更厚、更有存在感。
/// primary = 实心强调色（保存并启动），danger = 浅红（停止 frpc），其余为白底描边。
fn bar_btn(
    ui: &mut egui::Ui,
    label: &str,
    width: f32,
    primary: bool,
    danger: bool,
) -> egui::Response {
    let (text, idle, hover, stroke) = if primary {
        (
            egui::Color32::WHITE,
            ACCENT,
            ACCENT_DEEP,
            egui::Stroke::NONE,
        )
    } else if danger {
        (
            CRASHED,
            egui::Color32::from_rgb(253, 242, 242),
            egui::Color32::from_rgb(250, 231, 231),
            egui::Stroke::new(1.0, egui::Color32::from_rgb(240, 200, 200)),
        )
    } else {
        (
            ACCENT_DEEP,
            egui::Color32::WHITE,
            egui::Color32::from_rgb(240, 247, 236),
            egui::Stroke::new(1.0, CARD_STROKE),
        )
    };
    state_btn(
        ui,
        label,
        text,
        idle,
        hover,
        stroke,
        stroke,
        10.0,
        Some(egui::vec2(width, 38.0)),
    )
}

/// 透明 ghost 按钮：常态看不见底，悬停浮出薄荷底 + 描边 + 手型指针
/// 次要按钮：白底 + 细描边（看起来就是按钮，而不是普通文字/状态）；悬停变薄荷底。
fn ghost_btn(ui: &mut egui::Ui, label: &str, color: egui::Color32) -> egui::Response {
    state_btn(
        ui,
        label,
        color,
        CARD,
        MINT,
        egui::Stroke::new(1.0, CARD_STROKE),
        egui::Stroke::new(1.0, egui::Color32::from_rgb(197, 219, 189)),
        8.0,
        None,
    )
}

/// 卡片内部的折叠小节：默认收起长列表/说明，需要时点标题左侧箭头展开。
fn foldable<R>(
    ui: &mut egui::Ui,
    title: &str,
    id: &str,
    default_open: bool,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let sid = ui.make_persistent_id(("hc_fold", id));
    let state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), sid, default_open);
    let (_btn, _hdr, body) = state
        .show_header(ui, |ui| {
            ui.label(egui::RichText::new(title).size(12.0).strong().color(MUTED));
        })
        .body(|ui| add(ui));
    body.map(|b| b.inner)
}

/// 卡片内的小节标题：左侧一根草绿短竖条 + 加粗标题，明显区别于状态标签和按钮。
fn section_title(ui: &mut egui::Ui, title: &str) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(egui::vec2(3.0, 14.0), egui::Sense::hover());
        ui.painter().rect_filled(r, 1.5, ACCENT);
        ui.add_space(3.0);
        ui.label(egui::RichText::new(title).size(13.5).strong().color(INFO));
    });
    ui.add_space(2.0);
}

/// 顶部卡片页导航的一格：图标 + 标题（+ 可选未读数）。
///
/// 全部用方形卡片：选中 = 薄荷底 + 草绿描边，未选中 = 白底浅描边；
/// 不再用胶囊/药丸形状。返回 true 表示被点击。
fn card_tab(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    selected: bool,
    size: egui::Vec2,
    unread: usize,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let hovered = resp.hovered();
    let painter = ui.painter();
    if selected {
        painter.add(
            egui::epaint::Shadow {
                offset: egui::vec2(0.0, 3.0),
                blur: 10.0,
                spread: 0.0,
                color: egui::Color32::from_rgba_unmultiplied(84, 122, 92, 22),
            }
            .as_shape(rect, 14.0),
        );
    }
    painter.rect(
        rect,
        14.0,
        if selected {
            MINT
        } else if hovered {
            egui::Color32::from_rgb(248, 252, 245)
        } else {
            CARD
        },
        egui::Stroke::new(
            if selected { 1.4 } else { 1.0 },
            if selected {
                ACCENT
            } else if hovered {
                egui::Color32::from_rgb(198, 222, 189)
            } else {
                CARD_STROKE
            },
        ),
    );
    let icon_center = egui::pos2(rect.left() + 20.0, rect.center().y);
    crate::icons::paint(
        painter,
        egui::Rect::from_center_size(icon_center, egui::vec2(19.0, 19.0)),
        icon,
        if selected { ACCENT_DEEP } else { MUTED },
    );
    // 标签太长时自动缩小字号，避免 6 个页签在最小窗口宽度下互相压到（例如
    // 「Nginx 反代（测试）」）；字号最小 9.5，保证还能看清。
    let text_color = if selected { ACCENT_DEEP } else { INFO };
    let avail_w = (rect.width() - 34.0 - 8.0).max(24.0);
    let mut font_size = 13.5_f32;
    let galley = loop {
        let g = painter.layout_no_wrap(
            label.to_owned(),
            egui::FontId::proportional(font_size),
            text_color,
        );
        if g.size().x <= avail_w || font_size <= 9.5 {
            break g;
        }
        font_size -= 0.5;
    };
    let text_y = rect.center().y - galley.size().y / 2.0;
    painter.galley(egui::pos2(rect.left() + 34.0, text_y), galley, text_color);
    if unread > 0 {
        let text = if unread > 99 {
            "99+".to_string()
        } else {
            unread.to_string()
        };
        let c = egui::pos2(rect.right() - 12.0, rect.top() + 12.0);
        painter.circle_filled(c, 9.0, CRASHED);
        painter.text(
            c,
            egui::Align2::CENTER_CENTER,
            text,
            egui::FontId::proportional(9.0),
            egui::Color32::WHITE,
        );
    }
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

/// 一个可切换的选项卡片（单选/多选的小部件，方形卡片、不是胶囊）。
fn choice_card(ui: &mut egui::Ui, label: &str, selected: bool) -> bool {
    let font = egui::FontId::proportional(13.0);
    let text_w = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), INFO)
        .size()
        .x;
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(text_w + 30.0, 34.0),
        egui::Sense::click(),
    );
    let hovered = resp.hovered();
    let enabled = ui.is_enabled();
    ui.painter().rect(
        rect,
        9.0,
        if !enabled {
            ROW
        } else if selected {
            MINT
        } else if hovered {
            egui::Color32::from_rgb(248, 252, 245)
        } else {
            egui::Color32::WHITE
        },
        egui::Stroke::new(
            if selected { 1.4 } else { 1.0 },
            if selected {
                ACCENT
            } else if hovered && enabled {
                egui::Color32::from_rgb(198, 222, 189)
            } else {
                CARD_STROKE
            },
        ),
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        font,
        if !enabled {
            FAINT
        } else if selected {
            ACCENT_DEEP
        } else {
            INFO
        },
    );
    if hovered && enabled {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    enabled && resp.clicked()
}

/// 一排顶部可切换卡片。返回被点击的目标（无点击 = None）。
fn tab_row<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    tabs: &[(T, &'static str, Icon)],
    selected: T,
) -> Option<T> {
    if tabs.is_empty() {
        return None;
    }
    let gap = 8.0;
    let spacing = gap + ui.spacing().item_spacing.x;
    let n = tabs.len() as f32;
    let width = ((ui.available_width() - spacing * (n - 1.0)) / n).clamp(88.0, 190.0);
    let mut target = None;
    ui.horizontal(|ui| {
        for (i, (t, label, icon)) in tabs.iter().enumerate() {
            if card_tab(ui, *icon, label, *t == selected, egui::vec2(width, 50.0), 0) {
                target = Some(*t);
            }
            if i + 1 < tabs.len() {
                ui.add_space(gap);
            }
        }
    });
    target
}
/// 临时改某个弹窗的标题栏底色（egui 的标题栏取自 widgets.open.weak_bg_fill），
/// 画完再把全局样式还原，避免影响后续窗口。
fn with_title_bg<R>(ctx: &egui::Context, fill: egui::Color32, f: impl FnOnce() -> R) -> R {
    let old = ctx.style().clone();
    ctx.style_mut(|s| s.visuals.widgets.open.weak_bg_fill = fill);
    let r = f();
    ctx.set_style(old);
    r
}

impl Ui {
    fn new(st: Arc<AppState>, start_hidden: bool) -> Self {
        let cfg = st.cfg();
        // 未同意使用条款时不能后台隐藏启动：条款页必须让用户看见（否则进程静默在托盘里，
        // 用户既不知道要用它，也没有机会点同意/退出）。
        let start_hidden = start_hidden && cfg.terms.accepted;
        let msgs = st.messages();
        let devs = st.devices();
        // 使用条款同意之前不创建托盘图标：条款页是进入程序的闸门，用户点
        // 「不同意并退出」时进程直接结束，如果此时已经有托盘图标，任务栏会留下
        // 一个「幽灵图标」（点它没反应，直到鼠标扫过才消失）。同意后再由
        // `ensure_tray()` 补建。
        let tray = if cfg.terms.accepted {
            match crate::tray::build(&cfg.server_name) {
                Ok(t) => Some(t),
                Err(e) => {
                    st.log(format!("托盘图标创建失败（不影响服务）: {e}"));
                    None
                }
            }
        } else {
            None
        };
        Self {
            msg_len: msgs.len(),
            unread: 0,
            // 启动时把每个会话的「已读线」推到各自最新：冷启动不冒一堆红点。
            chat_dev: devs
                .first()
                .map(|d| d.token_hash.clone())
                .unwrap_or_else(|| {
                    if msgs.iter().any(|m| m.device_id.is_empty()) {
                        LEGACY_CHAT.to_string()
                    } else {
                        String::new()
                    }
                }),
            read_by_dev: {
                let mut r = std::collections::HashMap::new();
                for m in &msgs {
                    let e = r.entry(m.device_id.clone()).or_insert(0u64);
                    *e = (*e).max(m.id);
                }
                r
            },
            push_jobs: Vec::new(),
            push_ver_seen: u64::MAX,
            chat_scroll_bottom: true,
            msgs,
            dev_ver: 0,
            devs,
            dev_remark: None,
            dev_name_msg: None,
            terms_err: String::new(),
            qr: None,
            avatar: None,
            input: String::new(),
            tab: match std::env::var("HTTPCORE_TAB").as_deref() {
                Ok("chat") => Tab::Chat,
                Ok("files") => Tab::Files,
                Ok("devices") => Tab::Devices,
                Ok("security") => Tab::Security,
                Ok("services") => Tab::Services,
                Ok("service") => Tab::Services,
                Ok("tunnel") => Tab::Tunnel,
                Ok("settings") => Tab::Settings,
                _ => Tab::Home,
            },
            set_page: match std::env::var("HTTPCORE_SET_PAGE").as_deref() {
                Ok("startup") => SetPage::Startup,
                Ok("lock") | Ok("ui") => SetPage::UiLock,
                Ok("playback") => SetPage::Playback,
                Ok("pairing") => SetPage::Pairing,
                Ok("logs") => SetPage::Logs,
                Ok("about") => SetPage::About,
                _ => SetPage::Server,
            },
            sec_page: SecPage::Overview,
            dev_page: DevPage::Paired,
            tun_page: match std::env::var("HTTPCORE_TUN_PAGE").as_deref() {
                Ok("direct") | Ok("ipv6") => TunPage::Direct,
                Ok("frp") => TunPage::Frp,
                Ok("nginx") | Ok("ng") => TunPage::Nginx,
                Ok("cert") => TunPage::Cert,
                _ => TunPage::Overview,
            },
            svc_page: match std::env::var("HTTPCORE_SVC_PAGE").as_deref() {
                Ok("file") => SvcPage::File,
                Ok("remote") => SvcPage::Remote,
                // 旧链接（ddns/ipv6/direct/frp/nginx）已合并/迁走，配置统一在「穿透」页。
                _ => SvcPage::Overview,
            },
            ng_page: match std::env::var("HTTPCORE_NG_PAGE").as_deref() {
                Ok("frp") => NgPage::Frp,
                _ => NgPage::Ddns,
            },
            show_pair_info: !matches!(
                std::env::var("HTTPCORE_HIDE_PAIR").as_deref(),
                Ok("1") | Ok("true") | Ok("yes") | Ok("on")
            ),
            frp_filter: std::env::var("HTTPCORE_FRP_FILTER")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "all".into()),
            ui_locked: cfg.ui_lock.enabled && !cfg.ui_lock.hash.is_empty(),
            lock_pw: String::new(),
            lock_err: String::new(),
            lock_tries: 0,
            lock_focus: true,
            was_minimized: false,
            lock_old_pw: String::new(),
            lock_new_pw: String::new(),
            lock_new_pw2: String::new(),
            lock_msg: None,
            admin_msg: None,
            server_msg: None,
            admin_rx: None,
            file_path: String::new(),
            entries: Vec::new(),
            file_view: FileView::List,
            sort: fsops::SortMode::New,
            selecting: false,
            selected: BTreeSet::new(),
            file_dirty: true,
            log_export: None,
            feedback_msg: None,
            guide: match std::env::var("HTTPCORE_GUIDE").as_deref() {
                Ok("ipv6") | Ok("direct") | Ok("ddns") => Some(GuideKind::Ipv6),
                Ok("frp") => Some(GuideKind::Frp),
                Ok("nginx") | Ok("ng") => Some(GuideKind::Nginx),
                _ => None,
            },
            edit_port: cfg.port.to_string(),
            edit_name: cfg.server_name.clone(),
            edit_root: cfg.share_root.clone(),
            edit_allow: cfg.allow_edit,
            update_mirror: cfg.update.mirror.clone(),
            update_msg: None,
            update_check_rx: None,
            update_install_rx: None,
            update_checking: false,
            update_installing: false,
            update_latest: None,
            update_popup: None,
            update_dismissed_version: String::new(),
            update_startup_checked: false,
            about_msg: None,
            tray,
            quit: false,
            hidden: start_hidden,
            start_hidden_pending: start_hidden,
            category: String::new(),
            cat_entries: Vec::new(),
            cat_loading: false,
            cat_rx: None,
            cat_scan_key: String::new(),
            search_query: String::new(),
            search_entries: Vec::new(),
            search_key: String::new(),
            search_rx: None,
            search_loading: false,
            dir_rx: None,
            dir_loading: false,
            dir_key: String::new(),
            dir_err: None,
            extract_rx: None,
            extract_ask: false,
            extract_pw: String::new(),
            extract_pending: None,
            pending: Vec::new(),
            confirm_clear: false,
            sec_confirm_pair: cfg.security.confirm_pair,
            sec_require_sig: cfg.security.client_gate.require_signature,
            tun: cfg.tunnel.clone(),
            tun_msg: None,
            frp_adv: false,
            frp_open: Vec::new(),
            frp_show_url: Vec::new(),
            tun_ipv6: Vec::new(),
            tun_auto_detected: false,
            svc: cfg.local_services.clone(),
            svc_msg: None,
            svc_allow_text: cfg
                .local_services
                .allow_ports
                .iter()
                .map(|p| p.to_string())
                .collect::<Vec<_>>()
                .join(","),
            nginx_cfg: cfg.nginx.clone(),
            nginx_msg: None,
            nginx_apply_pending: false,
            nginx_apply_base_ms: 0,
            nginx_apply_base_rev: 0,
            remote_cfg: cfg.remote.clone(),
            remote_cfg_dirty: false,
            remote_sessions: Vec::new(),
            remote_ver: 0,
            remote_ask: None,
            remote_pw: String::new(),
            remote_pw_err: String::new(),
            remote_pw_focus: false,
            remote_msg: None,
            show_lan_addr: false,
            show_remote_addr: false,
            show_remote_key: false,
            cert_cert: String::new(),
            cert_key: String::new(),
            cert_msg: None,
            frp_cert_target: String::new(),
            frp_cert_cert: String::new(),
            frp_cert_key: String::new(),
            frp_cert_msg: None,
            frp_cert_paste: false,
            frp_cert_pem: String::new(),
            frp_cert_key_pem: String::new(),
            fs_ver: 0,
            open_cooldown: None,
            confirm_revoke: None,
            confirm_rename: None,
            rename_text: String::new(),
            confirm_delete: None,
            props: None,
            preview: None,
            auto_preview: std::env::var("HTTPCORE_PREVIEW")
                .ok()
                .map(std::path::PathBuf::from),
            icon_applied: false,
            push_ask: None,
            push_devs: Vec::new(),
            push_rx: None,
            push_busy: false,
            push_consent_dismissed: std::collections::HashSet::new(),
            pending_flash: String::new(),
            push_consent_flash: 0,
            st,
        }
    }

    /// 启动检查一次；勾选自动检查后跨本地日期再查一次；手动检查随时可用。
    fn maybe_auto_update_check(&mut self) {
        if !self.st.cfg().terms.accepted {
            return;
        }
        if self.update_checking || self.update_installing {
            return;
        }
        if !self.update_startup_checked {
            // 启动检查一次（无论自动检查开关是否勾选）。
            self.update_startup_checked = true;
            self.start_update_check(false);
            return;
        }
        let cfg = self.st.cfg();
        if !cfg.update.auto {
            return;
        }
        let now = crate::state::now_ms();
        if cfg.update.last_check_ms <= 0
            || !same_local_day(cfg.update.last_check_ms, now)
        {
            self.start_update_check(false);
        }
    }

    fn start_update_check(&mut self, manual: bool) {
        if self.update_checking || self.update_installing {
            return;
        }
        let Some(updater) = find_updater_exe() else {
            self.update_msg = Some((
                false,
                "未找到更新程序 httpcore-updater.exe：请把它放在主程序同一目录".into(),
            ));
            return;
        };
        if manual {
            self.update_dismissed_version.clear();
        }
        let mirror = self.st.cfg().update.mirror;
        self.update_checking = true;
        self.update_msg = Some((true, "正在检查更新…".into()));
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("httpcore-update-check".into())
            .spawn(move || {
                let _ = tx.send(run_updater_check(&updater, &mirror));
                if let Some(ctx) = UI_CTX.get() {
                    ctx.request_repaint();
                }
            });
        if spawned.is_ok() {
            self.update_check_rx = Some(rx);
        } else {
            self.update_checking = false;
            self.update_msg = Some((false, "无法启动更新检查线程".into()));
        }
    }

    fn start_update_install(&mut self, chk: crate::update::UpdateCheck) {
        if self.update_checking || self.update_installing {
            return;
        }
        if chk.exe_url.is_empty() {
            self.update_msg = Some((false, "这个版本没有发布 Windows 主程序安装包".into()));
            return;
        }
        let Some(updater) = find_updater_exe() else {
            self.update_msg = Some((
                false,
                "未找到更新程序 httpcore-updater.exe：请把它放在主程序同一目录".into(),
            ));
            return;
        };
        let target = std::env::current_exe().ok().map(clean_path).unwrap_or_default();
        let home = clean_path(crate::config::app_dir());
        let hidden = crate::win::start_hidden_requested();
        let url = chk.exe_url.clone();
        let digest = chk.exe_digest.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("httpcore-update-install".into())
            .spawn(move || {
                let _ = tx.send(run_updater_install(
                    &updater,
                    &url,
                    &digest,
                    &target,
                    &home,
                    hidden,
                ));
                if let Some(ctx) = UI_CTX.get() {
                    ctx.request_repaint();
                }
            });
        if spawned.is_ok() {
            self.update_install_rx = Some(rx);
            self.update_installing = true;
            self.update_popup = None;
            self.update_msg = Some((
                true,
                "更新子进程正在下载安装包；校验通过后 HTTPcore 会自动退出并重启…".into(),
            ));
            self.st.log(format!("开始更新到 v{}（子进程下载/替换/重启）", chk.latest));
        } else {
            self.update_msg = Some((false, "无法启动更新安装线程".into()));
        }
    }

    /// 发现新版本时自动弹出的更新选项：立即更新 / 暂不更新 / 打开发布页。
    fn update_popup_modal(&mut self, ctx: &egui::Context) {
        let Some(chk) = self.update_popup.clone() else { return };
        let mut do_install = false;
        let mut dismiss = false;
        let mut open_page = false;
        let mut open_folder = false;
        egui::Window::new("发现新版本")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(430.0);
                ui.horizontal_wrapped(|ui| {
                    pill(ui, Some(RUNNING), &format!("新版本 v{}", chk.latest));
                    pill(ui, None, &format!("当前 v{}", chk.current));
                });
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new("HTTPcore 有新版本可用，检查/下载/替换由后台更新子进程完成。")
                        .size(12.0)
                        .color(MUTED),
                );
                if !chk.notes.is_empty() {
                    ui.add_space(6.0);
                    egui::Frame::none()
                        .fill(ROW)
                        .stroke(egui::Stroke::new(1.0, CARD_STROKE))
                        .rounding(egui::Rounding::same(10.0))
                        .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                        .show(ui, |ui| {
                            ui.set_width(390.0);
                            ui.label(egui::RichText::new(&chk.notes).size(11.5).color(INFO));
                        });
                }
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    if primary_btn(ui, "立即更新").clicked() {
                        do_install = true;
                    }
                    if tool_btn(ui, "暂不更新").clicked() {
                        dismiss = true;
                    }
                    if tool_btn(ui, "打开发布页").clicked() {
                        open_page = true;
                    }
                    if !chk.exe_url.is_empty() && tool_btn(ui, "打开更新目录").clicked() {
                        open_folder = true;
                    }
                });
                if self.update_installing {
                    ui.label(
                        egui::RichText::new("更新正在进行中…")
                            .size(11.0)
                            .color(ACCENT_DEEP),
                    );
                }
            });
        if open_page {
            crate::win::open_path(chk.release_url.clone());
        }
        if open_folder {
            crate::win::open_path(crate::config::app_dir().display().to_string());
        }
        if dismiss {
            self.update_dismissed_version = chk.latest.clone();
            self.update_popup = None;
            self.update_msg = Some((true, format!("已暂缓更新到 v{}，可在「关于 → 更新」里手动更新", chk.latest)));
        }
        if do_install {
            self.start_update_install(chk);
        }
    }

    fn poll(&mut self) {
        let all = self.st.messages();
        // 不只比长度：中间删一条又新增一条时长度不变，必须靠最后一条 id 识别
        if all.len() != self.msg_len || all.last().map(|m| m.id) != self.msgs.last().map(|m| m.id) {
            self.msg_len = all.len();
            self.msgs = all;
            // 收到新消息自动跟到最新
            self.chat_scroll_bottom = true;
        }
        // 未读：每台设备一个会话，人就在某个会话里时只把那个会话的已读线推到最新。
        if self.tab == Tab::Chat && !self.chat_dev.is_empty() {
            let key = self.chat_dev.clone();
            let newest = self
                .msgs
                .iter()
                .filter(|m| m.device_id == key)
                .map(|m| m.id)
                .max()
                .unwrap_or(0);
            let e = self.read_by_dev.entry(key).or_insert(0);
            if newest > *e {
                *e = newest;
            }
        }
        self.unread = unread_total(&self.msgs, &self.read_by_dev);
        let v = self.st.dev_ver.load(std::sync::atomic::Ordering::SeqCst);
        if v != self.dev_ver {
            self.dev_ver = v;
            self.devs = self.st.devices();
        }
        // 下发任务：只在版本号变化时重读（聊天框进度、设备页「进行中」共用）。
        let pv = self.st.push_version();
        if pv != self.push_ver_seen {
            self.push_ver_seen = pv;
            self.push_jobs = crate::push::list(&self.st, None);
        }
        // 选中的会话被删/没设备时自动落到第一台，再不行落到「旧版消息」。
        let legacy_exists = self.msgs.iter().any(|m| m.device_id.is_empty());
        if self.chat_dev == LEGACY_CHAT {
            if !legacy_exists {
                self.chat_dev.clear();
            }
        } else if !self.chat_dev.is_empty()
            && !self.devs.iter().any(|d| d.token_hash == self.chat_dev)
        {
            self.chat_dev.clear();
        }
        if self.chat_dev.is_empty() {
            self.chat_dev = self
                .devs
                .first()
                .map(|d| d.token_hash.clone())
                .or_else(|| legacy_exists.then(|| LEGACY_CHAT.to_string()))
                .unwrap_or_default();
        }
        let fv = self.st.fs_version();
        if fv != self.fs_ver {
            self.fs_ver = fv;
            self.file_dirty = true;
        }
        // 远程会话：只在登记表版本变化时重新拷贝，避免每帧加锁。
        let rv = self.st.remote.version();
        if rv != self.remote_ver {
            self.remote_ver = rv;
            self.remote_sessions = self.st.remote.list();
        }
        // 其它页面改了配置（例如关闭界面密码）时，未编辑状态下的本地副本跟着同步。
        if !self.remote_cfg_dirty {
            self.remote_cfg = self.st.cfg().remote;
        }
        self.pending = self
            .st
            .pending_list()
            .into_iter()
            .filter(|p| p.status == crate::state::PairStatus::Pending)
            .collect();
        if let Some(rx) = &self.update_check_rx {
            let got = match rx.try_recv() {
                Ok(r) => Some(r),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Some(Err("更新检查子进程异常结束".to_string()))
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = got {
                self.update_check_rx = None;
                self.update_checking = false;
                let mut c = self.st.cfg();
                c.update.last_check_ms = crate::state::now_ms();
                match result {
                    Ok(chk) => {
                        c.update.last_version = chk.latest.clone();
                        self.update_msg = Some((true, chk.note.clone()));
                        self.st.log(format!("检查更新：{}", chk.note));
                        if chk.newer && chk.latest != self.update_dismissed_version {
                            self.update_popup = Some(chk.clone());
                        }
                        self.update_latest = Some(chk);
                    }
                    Err(e) => {
                        self.update_msg = Some((false, format!("检查更新失败：{e}")));
                        self.st.log(format!("检查更新失败：{e}"));
                    }
                }
                if c.save().is_ok() {
                    self.st.set_cfg(c);
                }
            }
        }
        if let Some(rx) = &self.update_install_rx {
            let got = match rx.try_recv() {
                Ok(r) => Some(r),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Some(Err("更新子进程异常结束".to_string()))
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = got {
                self.update_install_rx = None;
                self.update_installing = false;
                match result {
                    Ok(()) => {
                        self.update_msg =
                            Some((true, "更新包已下载并校验，HTTPcore 正在退出并重启…".into()));
                    }
                    Err(e) => {
                        self.update_msg = Some((false, format!("更新失败：{e}")));
                        self.st.log(format!("更新失败：{e}"));
                    }
                }
            }
        }
        if let Some(rx) = &self.cat_rx {
            match rx.try_recv() {
                Ok(v) => {
                    self.cat_entries = v;
                    self.cat_loading = false;
                    self.cat_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.cat_loading = false;
                    self.cat_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.dir_rx {
            match rx.try_recv() {
                Ok(Ok(v)) => {
                    self.entries = v;
                    self.dir_loading = false;
                    self.dir_rx = None;
                    self.dir_err = None;
                }
                Ok(Err(e)) => {
                    self.entries.clear();
                    self.dir_loading = false;
                    self.dir_rx = None;
                    self.dir_err = Some(e);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.dir_loading = false;
                    self.dir_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.search_rx {
            match rx.try_recv() {
                Ok(v) => {
                    self.search_entries = v;
                    self.search_loading = false;
                    self.search_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.search_loading = false;
                    self.search_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.extract_rx {
            match rx.try_recv() {
                Ok(ev) => {
                    self.extract_rx = None;
                    match ev {
                        ExtractEvent::Done { files, dirs, bytes, dest, name } => {
                            self.st.log(format!(
                                "解压完成：{name}（{files} 个文件 / {dirs} 个文件夹，{} 字节）",
                                bytes
                            ));
                            self.st.add_notice(
                                "解压完成",
                                &format!("{name}：{files} 个文件 · {}", human_size(bytes)),
                                Some(dest),
                            );
                            self.dir_key.clear();
                        }
                        ExtractEvent::NeedPassword => {
                            self.extract_ask = true;
                        }
                        ExtractEvent::Failed(e) => {
                            self.st.log(format!("解压失败：{e}"));
                            self.extract_pending = None;
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.extract_rx = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
    if let Some(rx) = self.push_rx.take() {
            match rx.try_recv() {
                Ok(Ok(jobs)) => {
                    self.push_busy = false;
                    let n = jobs.len();
                    let files = jobs.first().map(|j| j.files).unwrap_or(0);
                    let bytes = jobs.first().map(|j| j.total_bytes).unwrap_or(0);
                    let online_devs = jobs.iter().filter(|j| self.st.is_online(&j.device)).count();
                    let body = format!(
                        "已下发到 {} 台设备（{} 台在线立即开始，{} 台离线排队）· {} 个文件 · {}",
                        n,
                        online_devs,
                        n - online_devs,
                        files,
                        human_size(bytes)
                    );
                    for job in &jobs {
                        self.st.log(format!(
                            "下发任务 #{}「{}」→ {}：{} 个文件",
                            job.id, job.title, job.device_name, job.files
                        ));
                    }
                    self.st.add_notice("下载到设备", &body, None);
                }
                Ok(Err(e)) => {
                    self.push_busy = false;
                    self.st.log(format!("下发失败：{e}"));
                    self.st.add_notice("下发失败", &e, None);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.push_busy = false,
                Err(std::sync::mpsc::TryRecvError::Empty) => self.push_rx = Some(rx),
            }
        }
        if let Some(rx) = &self.admin_rx {
            match rx.try_recv() {
                Ok(msg) => {
                    self.admin_msg = Some(msg);
                    self.admin_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.admin_rx = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
    }

    fn lock_now(&mut self) {
        let cfg = self.st.cfg();
        if cfg.ui_lock.enabled && !cfg.ui_lock.hash.is_empty() {
            self.ui_locked = true;
            self.lock_pw.clear();
            self.lock_err.clear();
            self.lock_focus = true;
            // 独立预览窗口不属于主窗口，锁屏时一并关掉，避免视频/图片留在桌面上
            if let Some(old) = self.preview.take() {
                if let Some(a) = &old.audio {
                    a.stop();
                }
            }
        }
    }

    fn try_unlock(&mut self) {
        let cfg = self.st.cfg();
        if cfg.ui_lock.verify(&self.lock_pw) {
            self.ui_locked = false;
            self.lock_tries = 0;
            self.lock_err.clear();
            self.lock_pw.clear();
            self.st.log("界面已解锁");
        } else {
            self.lock_tries = self.lock_tries.saturating_add(1);
            self.lock_err = if self.lock_tries >= 5 {
                "密码不对。忘记密码可关闭程序后编辑 data/config.json，把 ui_lock.enabled 改为 false。".into()
            } else {
                format!("密码不对（第 {} 次）", self.lock_tries)
            };
            self.lock_focus = true;
        }
    }

    /// 全窗口锁屏：只画锁屏，不渲染任何业务内容，截图/远程也看不到配对码和文件列表。
    /// 使用条款页（未同意时唯一可见的界面）。
    ///
    /// 正文来自 `docs/TERMS.md`，与安卓端共用同一份。条款不是点击即过的装饰：
    /// 文件共享、远程桌面、公网穿透都可能把数据暴露出去，用户必须看见风险再决定。
    /// 「不同意并退出」会直接结束进程；main 里也会等 `terms.accepted` 才启动监听，
    /// 所以不同意时不会有任何端口在听。
    /// 同意条款后补建托盘图标（未同意时 `Ui::new` 不会创建它）。
    /// 重复调用安全：已经创建过就什么都不做。
    fn ensure_tray(&mut self) {
        if self.tray.is_some() {
            return;
        }
        match crate::tray::build(&self.st.cfg().server_name) {
            Ok(t) => self.tray = Some(t),
            Err(e) => self.st.log(format!("托盘图标创建失败（不影响服务）: {e}")),
        }
    }

    fn terms_screen(&mut self, ctx: &egui::Context) {
        let (title, version) = crate::terms::heading();
        let sections = crate::terms::sections();
        let mut agreed = false;
        let mut denied = false;
        // 阅读条款用居中的独立窗口，不再铺满整个主窗口；小窗口时自动收窄，
        // 正文仍然放在独立滚动区里，底部按钮始终可见。
        let screen = ctx.screen_rect();
        let (win_w, win_h) = terms_window_size(screen.width(), screen.height());
        let frame = egui::Frame::window(&ctx.style())
            .fill(CARD)
            .stroke(egui::Stroke::new(1.0, CARD_STROKE))
            .rounding(egui::Rounding::same(20.0))
            .inner_margin(egui::Margin::symmetric(22.0, 18.0))
            .shadow(egui::epaint::Shadow {
                offset: egui::vec2(0.0, 8.0),
                blur: 22.0,
                spread: 0.0,
                color: egui::Color32::from_black_alpha(20),
            });
        egui::Window::new(&title)
            .frame(frame)
            .collapsible(false)
            .resizable(false)
            .movable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 16.0])
            .fixed_size([win_w, win_h])
            .show(ctx, |ui| {
                ui.set_width(win_w);
                ui.vertical_centered(|ui| {
                    ui.label(egui::RichText::new(&version).size(11.0).color(MUTED));
                });
                if !self.terms_err.is_empty() {
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(&self.terms_err)
                            .size(11.0)
                            .color(CRASHED),
                    );
                }
                ui.add_space(10.0);
                let hint = "同意后才能使用 HTTPcore；不同意会立即退出程序，且不会启动任何服务监听。";
                // 底部按钮行固定高度，正文独立滚动：条款很长，不能把按钮挤出窗口。
                let scroll_h = (ui.available_height() - 78.0).max(120.0);
                egui::Frame::none()
                    .fill(egui::Color32::from_rgb(247, 251, 245))
                    .stroke(egui::Stroke::new(1.0, CARD_STROKE))
                    .rounding(egui::Rounding::same(14.0))
                    .inner_margin(egui::Margin::symmetric(18.0, 12.0))
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(scroll_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                for (i, (sec, body)) in sections.iter().enumerate() {
                                    // 第一条用警示色：这是作者最想让人看到的一条
                                    let color = if i == 0 { CRASHED } else { ACCENT_DEEP };
                                    ui.label(
                                        egui::RichText::new(sec).size(13.5).strong().color(color),
                                    );
                                    ui.add_space(3.0);
                                    for line in body {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(line).size(12.0).color(INFO),
                                            )
                                            .wrap(),
                                        );
                                        ui.add_space(2.0);
                                    }
                                    ui.add_space(7.0);
                                }
                            });
                    });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(hint).size(11.0).color(MUTED)).wrap(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if primary_btn(ui, "我已阅读并同意").clicked() {
                            agreed = true;
                        }
                        if danger_btn(ui, "不同意并退出").clicked() {
                            denied = true;
                        }
                    });
                });
            });

        if denied {
            self.st.log("用户不同意使用条款，退出 HTTPcore");
            // 真正退出：不留托盘图标、不拖 frpc 子进程（父进程 TerminateProcess
            // 不会自动带走子进程，这里显式清理），然后结束进程。
            self.quit = true;
            if let Some(t) = &self.tray {
                crate::tray::hide(t);
            }
            crate::tunnel::kill_global_frp();
            crate::win::exit_app();
        }
        if agreed {
            let mut c = self.st.cfg();
            c.terms.accepted = true;
            c.terms.accepted_version = crate::terms::VERSION;
            c.terms.accepted_ms = crate::state::now_ms();
            match c.save() {
                Ok(_) => {
                    self.st.set_cfg(c);
                    self.terms_err.clear();
                    // 条款同意后才创建托盘：进入主界面时右侧/右下角的托盘入口与
                    // 「关窗收托盘」行为都依赖它。
                    self.ensure_tray();
                    self.st.log(format!("用户已同意使用条款 v{}", crate::terms::VERSION));
                }
                Err(e) => {
                    // 保存失败不能「假装同意」：界面下一帧还会显示条款页，并给出原因。
                    self.terms_err = format!("同意状态保存失败：{e}（请检查 data 目录是否可写）");
                    self.st.log(format!("保存条款同意状态失败: {e}"));
                }
            }
        }
    }

    fn lock_screen(&mut self, ctx: &egui::Context) {
        const CARD_W: f32 = 480.0;
        const BTN_W: f32 = 180.0;
        const BTN_GAP: f32 = 18.0;
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(BG_TOP)
                    .inner_margin(egui::Margin::symmetric(24.0, 24.0)),
            )
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    let h = ui.available_height();
                    // 卡片大约 360 高，在剩余空间里垂直居中（太矮时保留边距）。
                    ui.add_space(((h - 360.0) * 0.5).max(20.0));
                    egui::Frame::none()
                        .fill(CARD)
                        .stroke(egui::Stroke::new(1.0, CARD_STROKE))
                        .rounding(egui::Rounding::same(22.0))
                        .shadow(egui::epaint::Shadow {
                            offset: egui::vec2(0.0, 8.0),
                            blur: 22.0,
                            spread: 0.0,
                            color: egui::Color32::from_black_alpha(18),
                        })
                        .inner_margin(egui::Margin::symmetric(36.0, 30.0))
                        .show(ui, |ui| {
                            ui.set_width(CARD_W);
                            ui.vertical_centered(|ui| {
                                let (r, _) = ui.allocate_exact_size(
                                    egui::vec2(60.0, 60.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().circle_filled(r.center(), 30.0, MINT);
                                ui.painter().circle_stroke(
                                    r.center(),
                                    29.0,
                                    egui::Stroke::new(1.0, CARD_STROKE),
                                );
                                crate::icons::paint(
                                    ui.painter(),
                                    r.shrink(17.0),
                                    Icon::Lock,
                                    ACCENT_DEEP,
                                );
                                ui.add_space(8.0);
                                ui.label(
                                    egui::RichText::new("界面已锁定")
                                        .size(30.0)
                                        .strong()
                                        .color(INFO),
                                );
                                ui.label(
                                    egui::RichText::new("输入界面密码后才能查看内容")
                                        .size(13.0)
                                        .color(MUTED),
                                );
                            });
                            ui.add_space(20.0);
                            let resp = password_input(ui, &mut self.lock_pw, 420.0, "界面密码");
                            if self.lock_focus {
                                resp.request_focus();
                                self.lock_focus = false;
                            }
                            if !self.lock_err.is_empty() {
                                ui.add_space(8.0);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&self.lock_err)
                                            .size(12.0)
                                            .color(CRASHED),
                                    )
                                    .wrap(),
                                );
                            }
                            ui.add_space(18.0);
                            let mut unlock = resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = BTN_GAP;
                                let row_w = BTN_W * 2.0 + BTN_GAP;
                                ui.add_space(((ui.available_width() - row_w) * 0.5).max(0.0));
                                if bar_btn(ui, "解锁", BTN_W, true, false).clicked() {
                                    unlock = true;
                                }
                                if bar_btn(ui, "退出程序", BTN_W, false, false).clicked() {
                                    self.st.log("用户在锁屏界面退出 HTTPcore");
                                    if let Some(t) = &self.tray {
                                        crate::tray::hide(t);
                                    }
                                    crate::win::exit_app();
                                }
                            });
                            if unlock {
                                self.try_unlock();
                            }
                        });
                });
            });
    }

    /// 配置教程窗口（IPv6 DDNS / frp / Nginx 反代）：正文直接编进程序，
    /// 以独立窗口 + 滚动区展示，不读写任何外部 TXT 文件。
    fn guide_window(&mut self, ctx: &egui::Context) {
        let Some(kind) = self.guide else {
            return;
        };
        let guide = guide_doc(kind);
        let mut open = true;
        let mut close_clicked = false;
        let screen = ctx.screen_rect();
        let (win_w, win_h) = terms_window_size(screen.width(), screen.height());
        let frame = egui::Frame::window(&ctx.style())
            .fill(CARD)
            .stroke(egui::Stroke::new(1.0, CARD_STROKE))
            .rounding(egui::Rounding::same(20.0))
            .inner_margin(egui::Margin::symmetric(22.0, 18.0))
            .shadow(egui::epaint::Shadow {
                offset: egui::vec2(0.0, 8.0),
                blur: 22.0,
                spread: 0.0,
                color: egui::Color32::from_black_alpha(20),
            });
        egui::Window::new(guide.title)
            .id(egui::Id::new("hc_guide_window"))
            .frame(frame)
            .collapsible(false)
            .resizable(false)
            .movable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 16.0])
            .fixed_size([win_w, win_h])
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_width(win_w);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(guide.subtitle)
                            .size(12.0)
                            .color(MUTED),
                    )
                    .wrap(),
                );
                ui.add_space(10.0);
                let scroll_h = (ui.available_height() - 58.0).max(120.0);
                egui::Frame::none()
                    .fill(egui::Color32::from_rgb(247, 251, 245))
                    .stroke(egui::Stroke::new(1.0, CARD_STROKE))
                    .rounding(egui::Rounding::same(14.0))
                    .inner_margin(egui::Margin::symmetric(18.0, 14.0))
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(scroll_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                for sec in guide.sections {
                                    ui.label(
                                        egui::RichText::new(sec.title)
                                            .size(13.5)
                                            .strong()
                                            .color(ACCENT_DEEP),
                                    );
                                    ui.add_space(3.0);
                                    for line in sec.lines {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(*line).size(12.0).color(INFO),
                                            )
                                            .wrap(),
                                        );
                                        ui.add_space(3.0);
                                    }
                                    ui.add_space(8.0);
                                }
                            });
                    });
                ui.add_space(8.0);
                ui.vertical_centered(|ui| {
                    if bar_btn(ui, "关闭", 140.0, false, false).clicked() {
                        close_clicked = true;
                    }
                });
            });
        if !open || close_clicked {
            self.guide = None;
        }
    }

    /// 侧栏头像纹理：编进 exe 的纳西妲立绘，居中裁成正方形后缩到 168px 一次。
    /// 不每帧拿原图缩放，圆头像在 1080p 窗口下也不会糊。
    fn avatar_texture(&mut self, ctx: &egui::Context) -> Option<egui::TextureHandle> {
        if let Some(t) = &self.avatar {
            return Some(t.clone());
        }
        let bytes = include_bytes!("../assets/ui/nahida_log.png");
        let img = image::load_from_memory(bytes).ok()?.to_rgba8();
        let (w, h) = img.dimensions();
        let side = w.min(h);
        let crop = image::imageops::crop_imm(&img, (w - side) / 2, (h - side) / 2, side, side)
            .to_image();
        let rgba = image::imageops::resize(
            &crop,
            168,
            168,
            image::imageops::FilterType::Lanczos3,
        );
        let pixels: Vec<egui::Color32> = rgba
            .pixels()
            .map(|p| egui::Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]))
            .collect();
        let tex = ctx.load_texture(
            "nahida_avatar",
            egui::ColorImage {
                size: [168, 168],
                pixels,
            },
            egui::TextureOptions::LINEAR,
        );
        self.avatar = Some(tex.clone());
        Some(tex)
    }

    fn qr_texture(&mut self, ctx: &egui::Context, text: &str) -> Option<egui::TextureHandle> {
        if let Some((k, t)) = &self.qr {
            if k == text {
                return Some(t.clone());
            }
        }
        let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
        let w = code.width();
        let colors = code.to_colors();
        let mut pixels: Vec<egui::Color32> = Vec::with_capacity(w * w);
        for c in colors {
            pixels.push(if c == qrcode::Color::Dark {
                egui::Color32::from_rgb(24, 40, 28)
            } else {
                egui::Color32::WHITE
            });
        }
        let img = egui::ColorImage { size: [w, w], pixels };
        let tex = ctx.load_texture("qr", img, egui::TextureOptions::NEAREST);
        self.qr = Some((text.to_string(), tex.clone()));
        Some(tex)
    }

    fn pair_uri(&self) -> String {
        let cfg = self.st.cfg();
        let ip = config::lan_ip();
        let fp = self.st.tls_fingerprint();
        let mut uri = format!(
            "httpcore://pair?host={ip}&port={}&code={}",
            cfg.port,
            self.st.pair_code()
        );
        if !fp.is_empty() {
            uri.push_str("&fp=");
            uri.push_str(&fp);
        }
        uri
    }

    fn handle_drops(&mut self, ctx: &egui::Context) {
        // 两条来源都收：egui 自己的拖放事件 + 原生 WM_DROPFILES（提权时绕过 UIPI）。
        let mut dropped = ctx.input(|i| i.raw.dropped_files.clone());
        for p in crate::win::take_dropped_paths() {
            dropped.push(egui::DroppedFile {
                path: Some(p),
                name: String::new(),
                mime: String::new(),
                last_modified: None,
                bytes: None,
            });
        }
        if dropped.is_empty() {
            return;
        }
        // 不管当前在哪个页签，拖进窗口都复制/递归复制到共享目录；
        // 在文件页时落到当前打开的子目录。消息页下发文件仍用输入框前的 📎 / 右键菜单。
        let cfg = self.st.cfg();
        let root = cfg.root();
        let target_rel = if self.tab == Tab::Files && self.category.is_empty() {
            self.file_path.clone()
        } else {
            String::new()
        };
        let dir = if target_rel.is_empty() { root.clone() } else { root.join(&target_rel) };
        if std::fs::create_dir_all(&dir).is_err() {
            self.st.log("拖拽失败：目标目录不可写");
            return;
        }
        let st = self.st.clone();
        let root2 = root.clone();
        std::thread::spawn(move || {
            let mut files = 0u64;
            let mut dirs = 0u64;
            for f in dropped {
                let Some(src) = f.path else { continue };
                // 浏览器拖入只有 bytes 的情况不支持（服务端只处理本机路径）
                let name = src.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                if name.is_empty() {
                    continue;
                }
                let is_dir = src.is_dir();
                // 防止把文件夹拖进它自己内部（否则递归复制会无限增长）
                if let (Ok(src_canon), Ok(dst_canon)) = (src.canonicalize(), dir.canonicalize()) {
                    if dst_canon.starts_with(&src_canon) {
                        st.log(format!("拖拽跳过「{name}」：不能把文件夹复制到它自己里面"));
                        continue;
                    }
                }
                let dest = unique_drop_dest(&dir, &name, is_dir);
                let result = if is_dir {
                    let mut copied = 0u64;
                    copy_dir_recursive(&src, &dest, &mut copied).map(|_| copied)
                } else {
                    std::fs::copy(&src, &dest).map(|_| 1u64)
                };
                match result {
                    Ok(n) => {
                        if is_dir {
                            dirs += 1;
                            files += n;
                        } else {
                            files += 1;
                        }
                        let rel = fsops::rel_of(&root2, &dest);
                        st.touch_fs("create", &rel);
                    }
                    Err(e) => st.log(format!("拖拽复制失败 {}: {e}", name)),
                }
            }
            if files > 0 || dirs > 0 {
                if dirs > 0 {
                    st.log(format!("已拖入 {files} 个文件、{dirs} 个文件夹到共享目录"));
                } else {
                    st.log(format!("已拖入 {files} 个文件到共享目录"));
                }
            }
        });
    }

    fn start_category_scan(&mut self) {
        let cfg = self.st.cfg();
        let root = cfg.root();
        let want = self.category.clone();
        let key = format!("{}|{}", self.category, self.st.fs_version());
        self.cat_scan_key = key;
        self.cat_loading = true;
        let (tx, rx) = std::sync::mpsc::channel();
        self.cat_rx = Some(rx);
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let mut budget = 20000usize;
            scan_walk(&root, &root, 0, &mut budget, &want, crate::state::now_ms(), &mut out);
            crate::fsops::sort_entries(&mut out, crate::fsops::SortMode::New);
            out.truncate(500);
            let _ = tx.send(out);
        });
    }

    /// 目录列表放到后台线程读：共享目录里几万个文件时，主线程不会再卡成 PPT。
    fn start_dir_scan(&mut self) {
        let cfg = self.st.cfg();
        let root = cfg.root();
        let rel = self.file_path.clone();
        let sort = self.sort;
        self.dir_key = format!("{}|{:?}|{}", rel, sort, self.st.fs_version());
        self.dir_loading = true;
        self.dir_err = None;
        let (tx, rx) = std::sync::mpsc::channel();
        self.dir_rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(scan_one_dir(&root, &rel, sort));
        });
    }

    /// 搜索同样放后台：以前在 UI 线程递归扫 2000 个条目，输入框都掉帧。
    fn start_search_scan(&mut self) {
        let cfg = self.st.cfg();
        let root = cfg.root();
        let query = self.search_query.trim().to_lowercase();
        self.search_key = format!("{query}|{}", self.st.fs_version());
        self.search_loading = true;
        let (tx, rx) = std::sync::mpsc::channel();
        self.search_rx = Some(rx);
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let mut budget = 2000usize;
            search_walk(&root, &root, 0, &mut budget, &query, &mut out);
            crate::fsops::sort_entries(&mut out, crate::fsops::SortMode::New);
            let _ = tx.send(out);
        });
    }

    /// 右键「解压」：解压在线程里做；需要密码时回到界面弹输入框。
    fn start_extract(
        &mut self,
        src: std::path::PathBuf,
        dest: std::path::PathBuf,
        name: String,
        password: Option<String>,
    ) {
        self.extract_ask = false;
        self.extract_pending = Some((src.clone(), dest.clone(), name.clone()));
        let (tx, rx) = std::sync::mpsc::channel();
        self.extract_rx = Some(rx);
        let st = self.st.clone();
        std::thread::spawn(move || {
            let ev = match crate::archive::extract(&src, &dest, password.as_deref()) {
                Ok(rep) => {
                    st.touch_fs("create", "");
                    ExtractEvent::Done {
                        files: rep.files,
                        dirs: rep.dirs,
                        bytes: rep.bytes,
                        dest: dest.to_string_lossy().to_string(),
                        name,
                    }
                }
                Err(crate::archive::ArchiveError::PasswordRequired) => ExtractEvent::NeedPassword,
                Err(e) => ExtractEvent::Failed(format!("{name}：{e}")),
            };
            let _ = tx.send(ev);
        });
    }

    fn draw_extract_pw(&mut self, ctx: &egui::Context) {
        if !self.extract_ask {
            return;
        }
        let mut open = self.extract_ask;
        let mut do_extract = false;
        let name = self
            .extract_pending
            .as_ref()
            .map(|(_, _, n)| n.clone())
            .unwrap_or_default();
        egui::Window::new("解压需要密码")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.set_width(320.0);
                ui.label(
                    egui::RichText::new(format!("「{name}」已加密，请输入密码"))
                        .size(13.0)
                        .color(INFO),
                );
                ui.add_space(6.0);
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut self.extract_pw)
                        .password(true)
                        .hint_text("压缩包密码")
                        .desired_width(300.0),
                );
                if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    do_extract = true;
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if primary_btn(ui, "解压").clicked() {
                        do_extract = true;
                    }
                    if tool_btn(ui, "取消").clicked() {
                        open = false;
                    }
                });
            });
        self.extract_ask = open;
        if do_extract {
            if let Some((src, dest, name)) = self.extract_pending.clone() {
                let pw = self.extract_pw.clone();
                self.extract_pw.clear();
                self.start_extract(src, dest, name, Some(pw));
            }
        }
    }
}

/// 读取一个目录（带重试），返回按 [sort] 排好序的条目。
fn scan_one_dir(root: &std::path::Path, rel: &str, sort: fsops::SortMode) -> Result<Vec<fsops::Entry>, String> {
    let dir = fsops::resolve(root, rel).map_err(|_| "路径不允许".to_string())?;
    let mut last: Option<std::io::Error> = None;
    for attempt in 0..3 {
        match std::fs::read_dir(&dir) {
            Ok(rd) => {
                let mut out = Vec::new();
                for e in rd.flatten() {
                    let name = e.file_name().to_string_lossy().to_string();
                    if name.starts_with('.')
                        || name.ends_with(".hcupload")
                        || name.ends_with(".hctmp")
                    {
                        continue;
                    }
                    if let Ok(meta) = e.metadata() {
                        out.push(fsops::entry_of(root, &e.path(), &meta));
                    }
                }
                fsops::sort_entries(&mut out, sort);
                return Ok(out);
            }
            Err(e) => {
                last = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(30 + attempt * 40));
            }
        }
    }
    Err(last.map(|e| e.to_string()).unwrap_or_default())
}

/// 拖拽落点重名时自动加 ` (n)`，文件夹不加扩展名。
fn unique_drop_dest(dir: &std::path::Path, name: &str, is_dir: bool) -> std::path::PathBuf {
    let mut dest = dir.join(name);
    let p = std::path::Path::new(name);
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| name.to_string());
    let ext = p
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();
    let mut i = 1;
    while dest.exists() {
        dest = if is_dir {
            dir.join(format!("{stem} ({i})"))
        } else {
            dir.join(format!("{stem} ({i}){ext}"))
        };
        i += 1;
    }
    dest
}

/// 暂存/硬链接一个本地文件或文件夹：同盘优先硬链接（不复制、不额外占空间），
/// 跨盘或硬链接失败再退回真实复制。用户的原文件永远不动。
fn stage_path(src: &std::path::Path, dst: &std::path::Path) -> Result<(), String> {
    let meta = std::fs::metadata(src)
        .map_err(|e| format!("读取「{}」失败：{e}", src.display()))?;
    if meta.is_dir() {
        std::fs::create_dir_all(dst).map_err(|e| format!("创建暂存目录失败：{e}"))?;
        let mut entries: Vec<std::path::PathBuf> = std::fs::read_dir(src)
            .map_err(|e| format!("读取目录「{}」失败：{e}", src.display()))?
            .flatten()
            .map(|e| e.path())
            .collect();
        entries.sort();
        for p in entries {
            let Some(name) = p.file_name() else { continue };
            stage_path(&p, &dst.join(name))?;
        }
        return Ok(());
    }
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建暂存目录失败：{e}"))?;
    }
    if std::fs::hard_link(src, dst).is_err() {
        std::fs::copy(src, dst).map_err(|e| format!("暂存「{}」失败：{e}", src.display()))?;
    }
    Ok(())
}

/// 把「共享目录外」的本地选择暂存进共享目录，返回（下发用相对路径, 暂存目录）。
fn stage_paths_into_share(
    st: &Arc<AppState>,
    local: &[std::path::PathBuf],
) -> Result<(Vec<String>, String), String> {
    let root = st.cfg().root();
    let canon_root = root
        .canonicalize()
        .map_err(|e| format!("共享目录不可用：{e}"))?;
    let mut rels: Vec<String> = Vec::new();
    let mut staging = String::new();
    for src in local {
        let canon = src
            .canonicalize()
            .map_err(|e| format!("读取「{}」失败：{e}", src.display()))?;
        if canon.starts_with(&canon_root) {
            let rel = crate::fsops::rel_of(&root, &canon);
            if !rel.is_empty() {
                rels.push(rel);
            }
            continue;
        }
        if staging.is_empty() {
            staging = format!(
                ".httpcore-send/{}-{}",
                crate::state::now_ms(),
                uuid::Uuid::new_v4().simple()
            );
        }
        let name = canon
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let is_dir = canon.is_dir();
        let dir = root.join(&staging);
        std::fs::create_dir_all(&dir).map_err(|e| format!("创建暂存目录失败：{e}"))?;
        let dst = unique_drop_dest(&dir, &name, is_dir);
        stage_path(&canon, &dst)?;
        let final_name = dst
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or(name);
        rels.push(format!("{staging}/{final_name}"));
    }
    if rels.is_empty() {
        return Err("没有可下发的文件".into());
    }
    Ok((rels, staging))
}

/// 后台线程：暂存 + 创建下发任务（可多设备同时下发）；创建失败时把刚建的暂存目录清掉。
fn stage_and_push_multi(
    st: &Arc<AppState>,
    devs: &[String],
    local: &[std::path::PathBuf],
    title: &str,
) -> Result<Vec<crate::db::PushJob>, String> {
    let (rels, staging) = stage_paths_into_share(st, local)?;
    match crate::push::create_multi_with_staging(st, devs, &rels, Some(title.to_string()), &staging) {
        Ok(jobs) => Ok(jobs),
        Err(e) => {
            crate::push::cleanup_staging(st, &staging);
            Err(e)
        }
    }
}

/// 递归复制文件夹（跳过符号链接，避免环），`copied` 累计复制出的文件数。
fn copy_dir_recursive(
    src: &std::path::Path,
    dst: &std::path::Path,
    copied: &mut u64,
) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            continue;
        }
        let to = dst.join(entry.file_name());
        if ft.is_dir() {
            copy_dir_recursive(&entry.path(), &to, copied)?;
        } else if ft.is_file() {
            std::fs::copy(entry.path(), &to)?;
            *copied += 1;
        }
    }
    Ok(())
}

/// 文件名/路径搜索（桌面文件页用，轻量预算防止全盘卡死）。
fn search_walk(
    root: &std::path::Path,
    dir: &std::path::Path,
    depth: usize,
    budget: &mut usize,
    query: &str,
    out: &mut Vec<fsops::Entry>,
) {
    if depth > 8 || *budget == 0 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if *budget == 0 {
            return;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name.ends_with(".hcupload") || name.ends_with(".hctmp") {
            continue;
        }
        let p = e.path();
        let Ok(meta) = e.metadata() else { continue };
        *budget -= 1;
        let rel = fsops::rel_of(root, &p);
        let hit = rel.to_lowercase().contains(query);
        if meta.is_dir() {
            search_walk(root, &p, depth + 1, budget, query, out);
            if hit {
                out.push(fsops::entry_of(root, &p, &meta));
            }
        } else if hit {
            out.push(fsops::entry_of(root, &p, &meta));
        }
    }
}

fn scan_walk(
    root: &std::path::Path,
    dir: &std::path::Path,
    depth: usize,
    budget: &mut usize,
    want: &str,
    now: i64,
    out: &mut Vec<fsops::Entry>,
) {
    if depth > 8 || *budget == 0 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if *budget == 0 {
            return;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name.ends_with(".hcupload") || name.ends_with(".hctmp") {
            continue;
        }
        let p = e.path();
        let Ok(meta) = e.metadata() else { continue };
        *budget -= 1;
        if meta.is_dir() {
            scan_walk(root, &p, depth + 1, budget, want, now, out);
        } else {
            let k = fsops::kind_of(&p);
            let hit = matches!(want, "" | "all" | "recent") || k == want;
            if hit {
                let e = fsops::entry_of(root, &p, &meta);
                if want != "recent" || fsops::is_recent(&e, now) {
                    out.push(e);
                }
            }
        }
    }
}

impl eframe::App for Ui {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // 排查用：HTTPCORE_FRAME_LOG=1 时每秒打印一次 update 次数 / 隐藏态，
        // 用来判断「收进托盘后吃满一个核」是不是在空跑重绘。
        if std::env::var("HTTPCORE_FRAME_LOG").is_ok() {
            use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
            static N: AtomicU64 = AtomicU64::new(0);
            static LAST: AtomicI64 = AtomicI64::new(0);
            let now = crate::state::now_ms();
            let n = N.fetch_add(1, Ordering::Relaxed) + 1;
            let last = LAST.load(Ordering::Relaxed);
            if now - last >= 1000 {
                LAST.store(now, Ordering::Relaxed);
                N.store(0, Ordering::Relaxed);
                eprintln!(
                    "[frame] {n}/s hidden={} minimized={} visible={}",
                    self.hidden,
                    crate::win::main_window_minimized(),
                    crate::win::main_window_visible(),
                );
            }
        }
        // 后台自启：首帧把窗口真正收进托盘（见字段注释）。
        // 没同意使用条款时必须把窗口显示出来：条款不能藏在托盘后面靠用户自己找。
        if self.start_hidden_pending {
            self.start_hidden_pending = false;
            if self.tray.is_some() && !self.quit && self.st.cfg().terms.accepted {
                crate::win::hide_main_window();
                self.hidden = true;
            }
        }
        // 用户又双击了一次 exe（单实例把它叫到前台）：明确告诉用户「已经在运行」，
        // 否则看起来像双击没反应、打不开第二个。
        if crate::win::take_activate_ping() {
            self.st.add_notice(
                "HTTPcore 已经在运行",
                "刚才的双击已把现有窗口叫到前台，不用再开第二个实例；要升级请先在托盘退出。",
                None,
            );
        }
        self.poll();
        paint_window(ctx);
        self.title_bar(ctx);
        resize_grips(ctx);
        // 更新子进程（无界面）发来退出信号：走和托盘退出相同的收尾（停 frpc/nginx、摘托盘）。
        if crate::win::take_external_quit() {
            self.st.log("收到管理程序的退出请求，HTTPcore 正在退出");
            self.quit = true;
            if let Some(t) = &self.tray {
                crate::tray::hide(t);
            }
            crate::tunnel::kill_global_frp();
            crate::win::exit_app();
        }

        // 使用条款闸门（v1.37）：同意之前只画条款页，业务界面一律不渲染。
        // 关窗 = 不同意：直接退出进程，而不是像主界面那样收进托盘。
        if !self.st.cfg().terms.accepted {
            self.terms_screen(ctx);
            if ctx.input(|i| i.viewport().close_requested()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.st.log("未同意使用条款时关闭窗口，退出 HTTPcore");
                // 关窗 = 不同意：和「不同意并退出」走同一条路——摘托盘、停 frpc、结束进程。
                self.quit = true;
                if let Some(t) = &self.tray {
                    crate::tray::hide(t);
                }
                crate::tunnel::kill_global_frp();
                crate::win::exit_app();
            }
            ctx.request_repaint_after(Duration::from_millis(400));
            return;
        }

        if !self.icon_applied && crate::win::main_window().is_some() {
            crate::win::apply_window_icon();
            self.icon_applied = true;
        }
        // 启动检查一次；勾选自动检查后跨本地日期再查；手动随时可查。
        self.maybe_auto_update_check();

        // 窗口显示状态以 Win32 为准：托盘线程直接 show/hide，不经过 UI 帧
        let visible = crate::win::main_window_visible();
        let minimized = crate::win::main_window_minimized();
        // 托盘创建失败时不能把窗口永久藏起来：自启后台模式也退回可见窗口
        if self.tray.is_none() && !visible && !self.quit {
            crate::win::show_main_window();
        }
        if self.hidden && visible && !minimized {
            self.hidden = false;
            // 每次从托盘重新打开界面都要重新解锁（「每次打开界面都需要密码」）
            self.lock_now();
        }
        if minimized && !self.was_minimized {
            self.lock_now();
        }
        self.was_minimized = minimized;
        // 后台（托盘隐藏 / 最小化）时停止高频重绘：以前最小化仍按 400ms 全量画一遍，
        // 大窗口 + OpenGL 会让「看着没动静」的进程一直吃 CPU。60 秒只为兜底刷新状态。
        let background = self.hidden || minimized || !visible;
        // 主窗口进了托盘/最小化：独立预览窗口如果还开着，视频解码线程会继续吃 CPU。
        // 以前只隐藏主窗口，预览窗口还在后台 60fps 重绘，看着「没在用」却一直高占用。
        if background && self.preview.is_some() {
            self.stop_preview();
            self.st.log("主窗口进入后台，已停止媒体预览以降低 CPU");
        }
        // 调试/自动化：HTTPCORE_OPEN_PREVIEW=<文件路径> 启动后自动打开内置预览。
        // 不需要鼠标点进文件列表，脚本能直接验证播放器（配合 HTTPCORE_PREVIEW_DEBUG 看日志）。
        // 必须等主窗口真的可见再开，否则会被上面「后台停止预览」当场收回。
        if !background && self.preview.is_none() && std::env::var("HTTPCORE_OPEN_PREVIEW").is_ok() {
            use std::sync::atomic::{AtomicBool, Ordering};
            static DONE: AtomicBool = AtomicBool::new(false);
            if !DONE.swap(true, Ordering::SeqCst) {
                if let Ok(path) = std::env::var("HTTPCORE_OPEN_PREVIEW") {
                    let p = std::path::PathBuf::from(&path);
                    let name = p
                        .file_name()
                        .map(|v| v.to_string_lossy().to_string())
                        .unwrap_or_else(|| path.clone());
                    let kind = crate::fsops::kind_of(&p);
                    self.open_media(ctx, p, name, &kind);
                }
            }
        }
        if self.tray.is_some() && !self.quit && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            // 主窗口收进托盘时，独立预览窗口也一起收掉，避免留下一个卡住的播放窗口
            if let Some(old) = self.preview.take() {
                if let Some(a) = &old.audio {
                    a.stop();
                }
            }
            // 收进托盘：Win32 层面挪到屏幕外（不用 SW_HIDE，原因见 win::hide_main_window）
            crate::win::hide_main_window();
            self.hidden = true;
            // 再打开时要重新输密码
            self.lock_now();
        }

        // 界面密码锁：只画锁屏，业务面板一概不渲染。
        if self.ui_locked {
            self.lock_screen(ctx);
            if visible && !minimized {
                ctx.request_repaint_after(Duration::from_millis(500));
            }
            return;
        }

        let _ = UI_CTX.set(ctx.clone());
        crate::win::set_drop_wake({
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        });
        crate::win::ensure_file_drop_hook();
        self.handle_drops(ctx);
        self.pending_modal(ctx);

        // 调试/截图用：HTTPCORE_PREVIEW=<文件路径> 启动时直接打开预览
        if let Some(path) = self.auto_preview.take() {
            let name = path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let kind = fsops::kind_of(&path);
            self.open_media(ctx, path, name, kind);
        }

        self.revoke_modal(ctx);
        self.confirm_delete_modal(ctx);
        self.rename_modal(ctx);
        self.push_modal(ctx);
        self.push_consent_modal(ctx);
        self.properties_modal(ctx);
        self.remote_pw_modal(ctx);
        self.update_popup_modal(ctx);
        self.draw_notices(ctx);
        self.draw_extract_pw(ctx);
        self.preview_window(ctx);
        self.guide_window(ctx);
        // 收进托盘（窗口已挪到屏幕外）后**不要再排任何重绘**：
        // 一是省电，二是避免「到期重绘」在不可见窗口上画不出来把事件循环挂在 Poll 上空转。
        // 重新显示走托盘线程的 show_main_window（会产生 WM_PAINT 唤醒循环），不需要定时兜底。
        let really_hidden = self.hidden || !crate::win::main_window_visible();
        if really_hidden {
            // 不请求重绘：让事件循环真正睡下去
        } else {
            ctx.request_repaint_after(Duration::from_millis(if background { 60_000 } else { 400 }));
        }

        let cfg = self.st.cfg();
        let ip = config::lan_ip();
        let running = self.st.up.load(std::sync::atomic::Ordering::Relaxed);

        // ---------------- 顶栏
        egui::TopBottomPanel::top("top")
            .exact_height(96.0)
            .frame(
                egui::Frame::none()
                    .fill(egui::Color32::TRANSPARENT)
                    .inner_margin(egui::Margin { left: 30.0, right: 30.0, top: 2.0, bottom: 8.0 }),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new("HTTPcore")
                                .font(egui::FontId::new(34.0, egui::FontFamily::Name("display".into())))
                                .color(ACCENT_DEEP),
                        );
                        ui.label(egui::RichText::new("局域网文件与消息中枢").size(13.0).color(MUTED));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // 远程会话全局面板：不管当前在哪个页面都能看到有人正在控制这台电脑，
                        // 点一下直接跳到「服务 → 远程桌面」断开。
                        if !self.remote_sessions.is_empty() {
                            let label = if self.remote_sessions.len() > 1 {
                                format!("远程控制中 · {}", self.remote_sessions.len())
                            } else {
                                "远程控制中".to_string()
                            };
                            let btn = egui::Button::new(
                                egui::RichText::new(label).size(12.0).strong()
                                    .color(egui::Color32::WHITE),
                            )
                            .fill(CRASHED)
                            .rounding(egui::Rounding::same(9.0));
                            if ui.add(btn).clicked() {
                                self.tab = Tab::Services;
                                self.svc_page = SvcPage::Remote;
                            }
                            ui.add_space(10.0);
                        }
                        pill(
                            ui,
                            Some(if running { RUNNING } else { CRASHED }),
                            if running { "服务运行中" } else { "服务未监听" },
                        );
                        ui.add_space(10.0);
                        pill(ui, None, &format!("已配对 {} 台", self.devs.len()));
                    });
                });
            });

        // ---------------- 侧栏
        egui::SidePanel::left("side")
            .resizable(false)
            .exact_width(228.0)
            .frame(
                egui::Frame::none()
                    .fill(egui::Color32::TRANSPARENT)
                    .inner_margin(egui::Margin::symmetric(16.0, 6.0)),
            )
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(84.0, 84.0), egui::Sense::hover());
                    let c = rect.center();
                    ui.painter().circle_filled(c, 42.0, MINT);
                    ui.painter().circle_stroke(c, 42.0, egui::Stroke::new(1.0, CARD_STROKE));
                    // 头像：纳西妲立绘居中裁圆，外圈再描一道草绿细边。
                    if let Some(tex) = self.avatar_texture(ctx) {
                        ui.put(
                            rect,
                            egui::Image::new(&tex)
                                .fit_to_exact_size(egui::vec2(84.0, 84.0))
                                .rounding(egui::Rounding::same(42.0)),
                        );
                        ui.painter().circle_stroke(
                            c,
                            41.0,
                            egui::Stroke::new(1.5, egui::Color32::from_rgb(140, 186, 136)),
                        );
                    }
                });
                ui.add_space(6.0);
                ui.vertical_centered(|ui| {
                    ui.label(egui::RichText::new("HTTPcore").size(14.0).strong().color(INFO));
                    ui.label(egui::RichText::new(format!("v{}", env!("CARGO_PKG_VERSION"))).size(11.0).color(FAINT));
                });
                ui.add_space(14.0);

                // 导航列表放进可滚动区域：窗口拖到最小高度时，最后一个「设置」
                // 以前会被窗口底部裁掉一半，还和左下角那两行文案叠在一起。
                // 先把底部文案的高度让出来，剩下的高度给导航，装不下就滚动。
                // 高度够就保留底部装饰文案；窗口拖矮时不画，把空间让给 8 个导航项；
                // 还不够就把按钮按比例压扁，保证「设置」不会被窗口底边切掉一半。
                let (show_footer, nav_h, btn_h) =
                    sidebar_metrics(ui.available_height(), ui.spacing().item_spacing.y);
                egui::ScrollArea::vertical()
                    .max_height(nav_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        for (t, label, icon) in [
                            (Tab::Home, "概览", Icon::Home),
                            (Tab::Chat, "消息", Icon::Chat),
                            (Tab::Files, "文件", Icon::Folder),
                            (Tab::Devices, "设备", Icon::Phone),
                            (Tab::Services, "服务", Icon::Plug),
                            (Tab::Tunnel, "穿透", Icon::Cloud),
                            (Tab::Security, "安全", Icon::Shield),
                            (Tab::Settings, "设置", Icon::Gear),
                        ] {
                            let sel = self.tab == t;
                            // 自己画整行：矢量图标直接落在按钮里，不用 emoji，也不受
                            // 系统 emoji 字体版本影响（缺字形时以前会变成小方块）。
                            let (rect, resp) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), btn_h),
                                egui::Sense::click(),
                            );
                            {
                                let painter = ui.painter();
                                if sel {
                                    painter.rect(
                                        rect,
                                        12.0,
                                        MINT,
                                        egui::Stroke::new(1.0, CARD_STROKE),
                                    );
                                } else if resp.hovered() {
                                    painter.rect(rect, 12.0, ROW_HOVER, egui::Stroke::NONE);
                                }
                                crate::icons::paint(
                                    painter,
                                    egui::Rect::from_center_size(
                                        egui::pos2(rect.left() + 23.0, rect.center().y),
                                        egui::vec2(19.0, 19.0),
                                    ),
                                    icon,
                                    if sel { ACCENT } else { MUTED },
                                );
                                painter.text(
                                    egui::pos2(rect.left() + 41.0, rect.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    label,
                                    egui::FontId::proportional(15.0),
                                    if sel { ACCENT_DEEP } else { INFO },
                                );
                            }
                            if resp.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            // 数字气泡：来消息时不用切页面，侧栏就能看到有几条未读；点开消息页立刻清空
                            if t == Tab::Chat && self.unread > 0 {
                                let text = if self.unread > 99 {
                                    "99+".to_string()
                                } else {
                                    self.unread.to_string()
                                };
                                let c =
                                    egui::pos2(rect.right() - 20.0, rect.center().y);
                                ui.painter().circle_filled(c, 10.0, CRASHED);
                                ui.painter().text(
                                    c,
                                    egui::Align2::CENTER_CENTER,
                                    text,
                                    egui::FontId::proportional(10.0),
                                    egui::Color32::WHITE,
                                );
                            }
                            if resp.clicked() {
                                self.go_tab(t);
                            }
                        }
                    });

                if show_footer {
                    ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                        ui.add_space(10.0);
                        ui.label(egui::RichText::new("支持IPV6").size(12.0).color(FAINT));
                    });
                }
            });
        // ---------------- 内容
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(egui::Color32::TRANSPARENT)
                    .inner_margin(egui::Margin {
                        left: 4.0,
                        right: 24.0,
                        // 顶部留白：顶部卡片/第一张卡片不能紧贴标题栏下的分隔线
                        top: 14.0,
                        bottom: 16.0,
                    }),
            )
            .show(ctx, |ui| {
                // 页内顶部卡片导航固定在滚动区上方：滚动内容时依然能直接切页
                match self.tab {
                    Tab::Security => {
                        if let Some(p) = tab_row(ui, &SecPage::ALL, self.sec_page) {
                            self.sec_page = p;
                        }
                    }
                    Tab::Devices => {
                        if let Some(p) = tab_row(ui, &DevPage::ALL, self.dev_page) {
                            self.dev_page = p;
                        }
                    }
                    Tab::Tunnel => {
                        if let Some(p) = tab_row(ui, &TunPage::ALL, self.tun_page) {
                            self.tun_page = p;
                        }
                    }
                    Tab::Services => {
                        if let Some(p) = tab_row(ui, &SvcPage::ALL, self.svc_page) {
                            self.svc_page = p;
                        }
                    }
                    Tab::Settings => {
                        if let Some(p) = tab_row(ui, &SetPage::ALL, self.set_page) {
                            self.set_page = p;
                        }
                    }
                    _ => {}
                }
                if matches!(
                    self.tab,
                    Tab::Security | Tab::Devices | Tab::Tunnel | Tab::Settings | Tab::Services
                ) {
                    ui.add_space(12.0);
                }
                // 未提权横幅：防火墙规则、计划任务、快捷方式都需要管理员。
                if !crate::win::is_elevated() {
                    let mut elevate = false;
                    egui::Frame::none()
                        .fill(WARN_BG)
                        .stroke(egui::Stroke::new(1.0, WARN_STROKE))
                        .rounding(egui::Rounding::same(10.0))
                        .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    egui::RichText::new(
                                        "⚠ 当前不是管理员：防火墙规则不会生效。请以管理员身份运行，或从桌面快捷方式打开。",
                                    )
                                    .size(13.0)
                                    .strong()
                                    .color(WARN_DEEP),
                                );
                                if tool_btn(ui, "以管理员身份重启").clicked() {
                                    elevate = true;
                                }
                                if let Some((ok, msg)) = &self.admin_msg {
                                    ui.label(
                                        egui::RichText::new(msg)
                                            .size(11.0)
                                            .color(if *ok { ACCENT_DEEP } else { CRASHED }),
                                    );
                                }
                            });
                        });
                    if elevate {
                        match crate::win::relaunch_elevated() {
                            Ok(()) => {
                                self.st.log("正在以管理员身份重启…");
                                crate::win::exit_app();
                            }
                            Err(e) => self.admin_msg = Some((false, e)),
                        }
                    }
                    ui.add_space(8.0);
                }
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    match self.tab {
                        Tab::Home => self.home(ui, ctx, &cfg, &ip),
                        Tab::Chat => self.chat(ui),
                        Tab::Files => self.files(ui),
                        Tab::Devices => self.devices(ui),
                        Tab::Services => self.services_page(ui, ctx, &cfg),
                        Tab::Tunnel => self.tunnel_page(ui, &cfg),
                        Tab::Security => self.security(ui, &cfg),
                        Tab::Settings => self.settings(ui),
                    }
                });
            });

        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        if hovering {
            let screen = ctx.screen_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("drop_hint"),
            ));
            painter.rect_filled(screen, 0.0, egui::Color32::from_rgba_unmultiplied(47, 74, 56, 150));
            painter.text(
                screen.center(),
                egui::Align2::CENTER_CENTER,
                "松开即可复制到共享目录",
                egui::FontId::new(22.0, egui::FontFamily::Name("display".into())),
                egui::Color32::WHITE,
            );
        }
    }
}


fn paint_window(ctx: &egui::Context) {
    let rect = ctx.screen_rect();
    let painter = ctx.layer_painter(egui::LayerId::background());
    painter.rect_filled(rect, 0.0, BG_TOP);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), BG_TOP);
    mesh.colored_vertex(rect.right_top(), BG_TOP);
    mesh.colored_vertex(rect.right_bottom(), BG_BOTTOM);
    mesh.colored_vertex(rect.left_bottom(), BG_BOTTOM);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
}

fn resize_grips(ctx: &egui::Context) {
    use egui::viewport::ResizeDirection as D;
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    if maximized {
        return;
    }
    let r = ctx.screen_rect();
    let g = 6.0;
    let c = 10.0;
    let grips: [(egui::Rect, D, egui::CursorIcon); 8] = [
        (
            egui::Rect::from_min_max(egui::pos2(r.left() + c, r.top()), egui::pos2(r.right() - c, r.top() + g)),
            D::North,
            egui::CursorIcon::ResizeVertical,
        ),
        (
            egui::Rect::from_min_max(egui::pos2(r.left() + c, r.bottom() - g), egui::pos2(r.right() - c, r.bottom())),
            D::South,
            egui::CursorIcon::ResizeVertical,
        ),
        (
            egui::Rect::from_min_max(egui::pos2(r.left(), r.top() + c), egui::pos2(r.left() + g, r.bottom() - c)),
            D::West,
            egui::CursorIcon::ResizeHorizontal,
        ),
        (
            egui::Rect::from_min_max(egui::pos2(r.right() - g, r.top() + c), egui::pos2(r.right(), r.bottom() - c)),
            D::East,
            egui::CursorIcon::ResizeHorizontal,
        ),
        (
            egui::Rect::from_min_max(egui::pos2(r.left(), r.top()), egui::pos2(r.left() + c, r.top() + c)),
            D::NorthWest,
            egui::CursorIcon::ResizeNwSe,
        ),
        (
            egui::Rect::from_min_max(egui::pos2(r.right() - c, r.top()), egui::pos2(r.right(), r.top() + c)),
            D::NorthEast,
            egui::CursorIcon::ResizeNeSw,
        ),
        (
            egui::Rect::from_min_max(egui::pos2(r.left(), r.bottom() - c), egui::pos2(r.left() + c, r.bottom())),
            D::SouthWest,
            egui::CursorIcon::ResizeNeSw,
        ),
        (
            egui::Rect::from_min_max(egui::pos2(r.right() - c, r.bottom() - c), egui::pos2(r.right(), r.bottom())),
            D::SouthEast,
            egui::CursorIcon::ResizeNwSe,
        ),
    ];
    egui::Area::new(egui::Id::new("hc_resize"))
        .fixed_pos(r.min)
        .order(egui::Order::Foreground)
        .interactable(true)
        .show(ctx, |ui| {
            for (i, (rect, dir, cursor)) in grips.iter().enumerate() {
                let resp = ui.interact(*rect, egui::Id::new(("hc_grip", i)), egui::Sense::drag());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(*cursor);
                }
                if resp.drag_started() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::BeginResize(*dir));
                }
            }
        });
}

impl Ui {
    /// 顶部卡片页导航切页：消息页点开即已读，文件页下次进入重新扫目录。
    fn go_tab(&mut self, t: Tab) {
        self.tab = t;
        if t == Tab::Settings {
            // 设置页顶部也有分类卡片，进来先停在第一张
            self.set_page = SetPage::Server;
        }
        if t == Tab::Chat {
            // 只把当前会话标成已读：其他设备的新消息仍然计数。
            let key = self.chat_dev.clone();
            if let Some(last) = self
                .msgs
                .iter()
                .filter(|m| m.device_id == key)
                .map(|m| m.id)
                .max()
            {
                self.read_by_dev.insert(key, last);
            }
            self.unread = unread_total(&self.msgs, &self.read_by_dev);
        }
        if t == Tab::Files {
            self.file_dirty = true;
        }
        if t == Tab::Services {
            self.svc_page = SvcPage::Overview;
        }
    }

    fn pending_modal(&mut self, ctx: &egui::Context) {
        let Some(p) = self.pending.first().cloned() else { return };
        let cfg = self.st.cfg();
        let timeout = cfg.security.pair_timeout_secs.max(5) as i64;
        let remain = (p.created + timeout * 1000 - crate::state::now_ms()).max(0) / 1000;
        // 新请求出现时闪一下任务栏，避免窗口在后台/用户没盯着时被忽略。
        if self.pending_flash != p.id {
            self.pending_flash = p.id.clone();
            crate::win::flash_taskbar();
        }
        let mut closed = false;
        let frame = egui::Frame::window(&ctx.style())
            .fill(WARN_BG)
            .stroke(egui::Stroke::new(1.5, WARN))
            .rounding(egui::Rounding::same(18.0));
        egui::Window::new("需要你同意 · 设备配对请求")
            .frame(frame)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.vertical_centered(|ui| {
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new("⚠ 需要你同意")
                            .size(22.0)
                            .strong()
                            .color(WARN_DEEP),
                    );
                    ui.label(
                        egui::RichText::new(if p.remote {
                            "异地设备想用访问密钥连接这台电脑"
                        } else {
                            "有设备想连接这台电脑"
                        })
                        .size(13.0)
                        .color(INFO),
                    );
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(if p.name.trim().is_empty() {
                            "未命名设备".to_string()
                        } else {
                            p.name.clone()
                        })
                        .size(26.0)
                        .strong()
                        .color(ACCENT_DEEP),
                    );
                    ui.label(egui::RichText::new(format!("来自 {}", p.ip)).size(12.0).color(MUTED));
                    ui.add_space(6.0);
                    pill(
                        ui,
                        Some(WARN),
                        if p.remote {
                            "异地访问密钥配对"
                        } else {
                            "局域网配对码配对"
                        },
                    );
                    ui.add_space(10.0);
                    egui::Frame::none()
                        .fill(CARD)
                        .stroke(egui::Stroke::new(1.0, WARN_STROKE))
                        .rounding(egui::Rounding::same(12.0))
                        .inner_margin(egui::Margin::symmetric(14.0, 10.0))
                        .show(ui, |ui| {
                            ui.set_width(360.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    egui::RichText::new(format!("{remain} 秒"))
                                        .size(34.0)
                                        .strong()
                                        .color(if remain <= 10 { CRASHED } else { WARN_DEEP }),
                                );
                                ui.label(
                                    egui::RichText::new("后自动拒绝 · 请在电脑上点「允许连接」")
                                        .size(12.0)
                                        .color(INFO),
                                );
                            });
                        });
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        ui.add_space(((ui.available_width() - 352.0) * 0.5).max(0.0));
                        ui.spacing_mut().item_spacing.x = 12.0;
                        let allow = egui::Button::new(
                            egui::RichText::new("允许连接")
                                .size(14.0)
                                .strong()
                                .color(egui::Color32::WHITE),
                        )
                        .fill(ACCENT)
                        .rounding(egui::Rounding::same(10.0));
                        if ui.add_sized([170.0, 40.0], allow).clicked() {
                            match crate::net::approve_pair(&self.st, &p.id) {
                                Some(_) => {
                                    self.st.log(format!(
                                        "已允许配对：{}（{}）",
                                        p.name, p.ip
                                    ));
                                }
                                None => {
                                    self.st.log(format!(
                                        "配对请求已失效：{}（{}）",
                                        p.name, p.ip
                                    ));
                                }
                            }
                            closed = true;
                        }
                        let deny = egui::Button::new(
                            egui::RichText::new("拒绝").size(14.0).strong().color(CRASHED),
                        )
                        .fill(egui::Color32::from_rgb(253, 242, 242))
                        .stroke(egui::Stroke::new(1.0, CRASHED))
                        .rounding(egui::Rounding::same(10.0));
                        if ui.add_sized([170.0, 40.0], deny).clicked() {
                            crate::net::deny_pair(&self.st, &p.id, "（手动拒绝）");
                            closed = true;
                        }
                    });
                    ui.add_space(2.0);
                });
            });
        if closed {
            self.pending.retain(|x| x.id != p.id);
            // 还有下一条待确认请求时，下一帧重新闪一次任务栏。
            self.pending_flash.clear();
        }
    }

    fn open_path_debounced(&mut self, path: String) {
        if let Some(t) = self.open_cooldown {
            if t.elapsed().as_millis() < 1500 {
                return;
            }
        }
        self.open_cooldown = Some(std::time::Instant::now());
        crate::win::open_path(path);
    }

    fn revoke_modal(&mut self, ctx: &egui::Context) {
        let Some(d) = self.confirm_revoke.clone() else {
            return;
        };
        let shown = d.display_name();
        let mut close = false;
        with_title_bg(ctx, TITLE_DANGER_BG, || {
            egui::Window::new("删除设备 · 二次确认")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.set_width(400.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            egui::RichText::new("⚠ 确认删除这台设备？")
                                .size(18.0)
                                .strong()
                                .color(CRASHED),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(shown.clone())
                                .size(20.0)
                                .strong()
                                .color(INFO),
                        );
                        if d.name.trim() != shown {
                            ui.label(
                                egui::RichText::new(format!("型号：{}", d.name))
                                    .size(11.0)
                                    .color(FAINT),
                            );
                        }
                    });
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(
                            "删除后该设备的配对令牌立即失效，并清空这台设备的会话消息与下发任务。\
                             以后想再次连接，需要用配对码或访问密钥重新配对，并且必须在这台电脑上点「允许连接」。",
                        )
                        .size(12.0)
                        .color(INFO),
                    );
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        ui.add_space(((ui.available_width() - 292.0) * 0.5).max(0.0));
                        ui.spacing_mut().item_spacing.x = 12.0;
                        let yes = egui::Button::new(
                            egui::RichText::new("确认删除").color(egui::Color32::WHITE),
                        )
                        .fill(CRASHED)
                        .rounding(egui::Rounding::same(9.0));
                        if ui.add_sized([140.0, 34.0], yes).clicked() {
                            match crate::state::remove_device_permanently(&self.st, &d.token_hash) {
                                Ok((_, n)) => {
                                    self.read_by_dev.remove(&d.token_hash);
                                    if self.chat_dev == d.token_hash {
                                        self.chat_dev.clear();
                                    }
                                    self.st.log(format!(
                                        "已删除设备 {}（清理 {n} 条会话消息；再次连接需电脑端同意）",
                                        shown
                                    ));
                                    self.devs = self.st.devices();
                                    self.confirm_revoke = None;
                                    close = true;
                                }
                                Err(e) => {
                                    self.st.log(format!("删除设备失败：{e}"));
                                    self.st.add_notice("删除设备失败", &e, None);
                                    close = true;
                                }
                            }
                        }
                        if ui.add_sized([140.0, 34.0], egui::Button::new("取消")).clicked() {
                            close = true;
                        }
                    });
                });
        });
        if close {
            self.confirm_revoke = None;
        }
    }

    fn confirm_delete_modal(&mut self, ctx: &egui::Context) {
        let Some(dc) = self.confirm_delete.clone() else {
            return;
        };
        let count = dc.items.len();
        let mut close = false;
        let mut do_delete = false;
        with_title_bg(ctx, TITLE_DANGER_BG, || {
        egui::Window::new(if count == 1 { "删除文件" } else { "批量删除" })
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(420.0);
                let title = if count == 1 {
                    format!("确认删除「{}」？", dc.items[0].1)
                } else {
                    format!("确认删除这 {count} 项？")
                };
                ui.label(egui::RichText::new(title).size(16.0).strong().color(INFO));
                if count > 1 {
                    let names = dc
                        .items
                        .iter()
                        .take(6)
                        .map(|(_, n)| n.as_str())
                        .collect::<Vec<_>>()
                        .join("、");
                    let more = if count > 6 { format!(" 等 {count} 项") } else { String::new() };
                    ui.label(
                        egui::RichText::new(format!("{names}{more}"))
                            .size(12.0)
                            .color(MUTED),
                    );
                }
                ui.label(
                    egui::RichText::new(
                        "删除后优先移入 Windows 系统回收站（资源管理器里可还原）；网络盘 / U 盘等没有系统回收站的位置，\
                     会移入共享目录的 .httpcore-trash。引用它的文件消息也会一起删除。",
                    )
                    .size(12.0)
                    .color(MUTED),
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.add_space(((ui.available_width() - 292.0) * 0.5).max(0.0));
                    ui.spacing_mut().item_spacing.x = 12.0;
                    let yes = egui::Button::new(
                        egui::RichText::new("确认删除").color(egui::Color32::WHITE),
                    )
                    .fill(CRASHED)
                    .rounding(egui::Rounding::same(9.0));
                    if ui.add_sized([140.0, 34.0], yes).clicked() {
                        do_delete = true;
                        close = true;
                    }
                    if ui.add_sized([140.0, 34.0], egui::Button::new("取消")).clicked() {
                        close = true;
                    }
                });
            });
        });
        if do_delete {
            let root = self.st.cfg().root();
            let mut removed: Vec<String> = Vec::new();
            for (path, _) in &dc.items {
                match fsops::move_to_trash(&root, path) {
                    Ok(true) => {
                        self.st.touch_fs("delete", path);
                        removed.push(path.clone());
                    }
                    Ok(false) => {}
                    Err(e) => self.st.log(format!("删除失败 {path}: {e}")),
                }
            }
            if !removed.is_empty() {
                let n = self.st.delete_messages_for_paths(&removed);
                if n > 0 {
                    self.st.log(format!("已删除 {} 项，并移除 {n} 条关联消息", removed.len()));
                } else {
                    self.st.log(format!("已删除 {} 项（已移入回收站）", removed.len()));
                }
            }
            self.file_dirty = true;
            self.selected.clear();
        }
        if close {
            self.confirm_delete = None;
        }
    }

    fn rename_modal(&mut self, ctx: &egui::Context) {
        let Some((path, old_name)) = self.confirm_rename.clone() else {
            return;
        };
        let mut text = self.rename_text.clone();
        let mut close = false;
        let mut do_rename = false;
        egui::Window::new("重命名")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(
                    egui::RichText::new(format!("把「{old_name}」改名为"))
                        .size(12.0)
                        .color(MUTED),
                );
                ui.add_space(6.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut text)
                        .desired_width(f32::INFINITY)
                        .hint_text("新名称"),
                );
                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    do_rename = true;
                    close = true;
                }
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.add_space(((ui.available_width() - 292.0) * 0.5).max(0.0));
                    ui.spacing_mut().item_spacing.x = 12.0;
                    let yes = egui::Button::new(
                        egui::RichText::new("确定").color(egui::Color32::WHITE),
                    )
                    .fill(ACCENT)
                    .rounding(egui::Rounding::same(9.0));
                    if ui.add_sized([140.0, 34.0], yes).clicked() {
                        do_rename = true;
                        close = true;
                    }
                    if ui.add_sized([140.0, 34.0], egui::Button::new("取消")).clicked() {
                        close = true;
                    }
                });
            });
        self.rename_text = text;
        if do_rename {
            let new_name = self.rename_text.trim().to_string();
            if !new_name.is_empty() && new_name != old_name {
                let parent = parent_of(&path);
                let to = if parent.is_empty() {
                    new_name
                } else {
                    format!("{parent}/{new_name}")
                };
                let root = self.st.cfg().root();
                match fsops::rename(&root, &path, &to) {
                    Ok(_) => {
                        self.st.touch_fs("rename", &to);
                        self.st.log(format!("已重命名：{path} → {to}"));
                        self.file_dirty = true;
                        self.selected.clear();
                    }
                    Err(e) => self.st.log(format!("重命名失败 {path}: {e:?}")),
                }
            }
        }
        if close {
            self.confirm_rename = None;
        }
    }

    fn properties_modal(&mut self, ctx: &egui::Context) {
        let Some(p) = self.props.clone() else { return };
        let mut close = false;
        let root = self.st.cfg().root();
        let abs = root.join(&p.path);
        let parent = parent_of(&p.path);
        let type_label = if p.is_dir {
            "文件夹".to_string()
        } else {
            match p.kind.as_str() {
                "image" => "图片".to_string(),
                "audio" => "音频".to_string(),
                "video" => "视频".to_string(),
                "text" => "文本".to_string(),
                "pdf" => "PDF".to_string(),
                "archive" => "压缩包".to_string(),
                "package" => "安装包".to_string(),
                _ => "文件".to_string(),
            }
        };
        egui::Window::new("属性")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.horizontal(|ui| {
                    file_kind_icon(ui, p.is_dir);
                    ui.label(
                        egui::RichText::new(&p.name)
                            .size(16.0)
                            .strong()
                            .color(INFO),
                    );
                });
                ui.add_space(8.0);
                egui::Grid::new("hc_props").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                    ui.label(egui::RichText::new("位置").size(12.0).color(MUTED));
                    ui.label(
                        egui::RichText::new(if parent.is_empty() {
                            "共享根目录".to_string()
                        } else {
                            parent.clone()
                        })
                        .size(12.0)
                        .color(INFO),
                    );
                    ui.end_row();
                    ui.label(egui::RichText::new("绝对路径").size(12.0).color(MUTED));
                    ui.label(
                        egui::RichText::new(abs.to_string_lossy().to_string())
                            .size(12.0)
                            .color(INFO),
                    );
                    ui.end_row();
                    ui.label(egui::RichText::new("类型").size(12.0).color(MUTED));
                    ui.label(egui::RichText::new(type_label).size(12.0).color(INFO));
                    ui.end_row();
                    ui.label(egui::RichText::new("大小").size(12.0).color(MUTED));
                    ui.label(
                        egui::RichText::new(if p.is_dir {
                            "—（文件夹）".to_string()
                        } else {
                            human_size(p.size)
                        })
                        .size(12.0)
                        .color(INFO),
                    );
                    ui.end_row();
                    ui.label(egui::RichText::new("修改时间").size(12.0).color(MUTED));
                    ui.label(
                        egui::RichText::new(crate::state::fmt_local(p.mtime, true, true))
                            .size(12.0)
                            .color(INFO),
                    );
                    ui.end_row();
                    ui.label(egui::RichText::new("只读").size(12.0).color(MUTED));
                    ui.label(
                        egui::RichText::new(if p.readonly { "是" } else { "否" })
                            .size(12.0)
                            .color(INFO),
                    );
                    ui.end_row();
                });
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.add_space(((ui.available_width() - 272.0) * 0.5).max(0.0));
                    ui.spacing_mut().item_spacing.x = 12.0;
                    let open = state_btn(
                        ui,
                        "打开所在位置",
                        ACCENT_DEEP,
                        MINT,
                        egui::Color32::from_rgb(221, 236, 213),
                        egui::Stroke::new(1.0, CARD_STROKE),
                        egui::Stroke::new(1.0, egui::Color32::from_rgb(197, 219, 189)),
                        9.0,
                        Some(egui::vec2(140.0, 34.0)),
                    );
                    if open.clicked() {
                        crate::win::reveal_in_explorer(&abs.to_string_lossy());
                    }
                    if ui.add_sized([120.0, 34.0], egui::Button::new("关闭")).clicked() {
                        close = true;
                    }
                });
            });
        if close {
            self.props = None;
        }
    }

    fn open_media(
        &mut self,
        ctx: &egui::Context,
        path: std::path::PathBuf,
        name: String,
        kind: &str,
    ) {
        if let Some(old) = self.preview.take() {
            if let Some(a) = &old.audio {
                a.stop();
            }
        }
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        match kind {
            "image" => match crate::preview::load_image(&path, 2200) {
                Some((rgba, w, h)) => {
                    let pixels: Vec<egui::Color32> = rgba
                        .chunks_exact(4)
                        .map(|c| egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]))
                        .collect();
                    let img = egui::ColorImage { size: [w as usize, h as usize], pixels };
                    let tex = ctx.load_texture(
                        format!("hc_preview:{}", name),
                        img,
                        egui::TextureOptions::LINEAR,
                    );
                    self.preview = Some(Preview {
                        path,
                        name,
                        kind: "image".into(),
                        tex: Some(tex),
                        audio: None,
                        err: None,
                        size,
                        img_size: (w, h),
                        zoom: 1.0,
                        pan: egui::Vec2::ZERO,
                        volume: 1.0,
                        video: None,
                        video_tex: None,
                        video_size: (0, 0),
                        frame_seq: 0,
                        frame_idle: 0,
                        raised: false,
                    });
                }
                None => {
                    self.st.log(format!("图片解码失败：{name}"));
                    self.preview = Some(Preview {
                        path,
                        name,
                        kind: "image".into(),
                        tex: None,
                        audio: None,
                        err: Some("这个图片格式内置解码器不支持".into()),
                        size,
                        img_size: (0, 0),
                        zoom: 1.0,
                        pan: egui::Vec2::ZERO,
                        volume: 1.0,
                        video: None,
                        video_tex: None,
                        video_size: (0, 0),
                        frame_seq: 0,
                        frame_idle: 0,
                        raised: false,
                    });
                }
            },
            "audio" => {
                let (audio, err) = match crate::preview::AudioHandle::play(&path) {
                    Ok(a) => (Some(a), None),
                    Err(e) => {
                        self.st.log(format!("音频播放失败：{e}"));
                        (None, Some(e))
                    }
                };
                let volume = audio.as_ref().map(|a| a.volume()).unwrap_or(1.0);
                self.preview = Some(Preview {
                    path,
                    name,
                    kind: "audio".into(),
                    tex: None,
                    audio,
                    err,
                    size,
                    img_size: (0, 0),
                    zoom: 1.0,
                    pan: egui::Vec2::ZERO,
                    volume,
                    video: None,
                    video_tex: None,
                    video_size: (0, 0),
                    frame_seq: 0,
                    frame_idle: 0,
                    raised: false,
                });
            }
            "video" => {
                let (video, err, volume) = match crate::video::VideoPlayer::open(
                    &path,
                    &self.st.cfg().video_decoder,
                ) {
                    Ok(v) => {
                        self.st.log(format!("开始播放视频：{name}"));
                        let vol = v.volume();
                        (Some(v), None, vol)
                    }
                    Err(e) => {
                        self.st.log(format!("视频播放失败：{name}: {e}"));
                        (None, Some(e), 1.0)
                    }
                };
                self.preview = Some(Preview {
                    path,
                    name,
                    kind: "video".into(),
                    tex: None,
                    audio: None,
                    err,
                    size,
                    img_size: (0, 0),
                    zoom: 1.0,
                    pan: egui::Vec2::ZERO,
                    volume,
                    video,
                    video_tex: None,
                    video_size: (0, 0),
                    frame_seq: 0,
                    frame_idle: 0,
                    raised: false,
                });
            }
            _ => {
                crate::win::open_path(path.to_string_lossy().to_string());
            }
        }
    }

    /// 关闭预览并停止音频/视频线程；进入后台时调用，避免后台继续解码和 60fps 重绘。
    fn stop_preview(&mut self) {
        if let Some(p) = self.preview.take() {
            if let Some(a) = &p.audio {
                a.stop();
            }
            if let Some(v) = &p.video {
                v.set_paused(true);
            }
        }
    }

    fn preview_window(&mut self, ctx: &egui::Context) {
        let Some(mut p) = self.preview.take() else { return };
        let mut close = false;
        let mut open_ext = false;
        let mut ctl = MediaCtl::default();
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close = true;
        }

        // 独立窗口：视频/音频/图片在单独的 OS 窗口里打开（可拖动、可最小化、可放到第二块屏）
        let viewport_id = egui::ViewportId::from_hash_of("hc_media_preview");
        let mut vb = egui::ViewportBuilder::default()
            .with_title(format!("HTTPcore · 预览 · {}", p.name))
            .with_inner_size([900.0, 640.0])
            .with_min_inner_size([560.0, 380.0])
            .with_resizable(true)
            .with_active(true)
            .with_decorations(true);
        if let Some((rgba, w, h)) = crate::icon::rgba(64) {
            vb = vb.with_icon(std::sync::Arc::new(egui::IconData {
                rgba,
                width: w,
                height: h,
            }));
        }

        ctx.show_viewport_immediate(viewport_id, vb, |vctx, _class| {
            // 预览窗口自己最小化时也别在后台解码/播放
            let preview_minimized = vctx.input(|i| i.viewport().minimized.unwrap_or(false));
            if preview_minimized {
                if let Some(v) = &p.video {
                    v.set_paused(true);
                }
                if let Some(a) = &p.audio {
                    a.set_playing(false);
                }
            }
            // 打开时把独立窗口提到最前（只做一次，之后不抢焦点）
            if !p.raised {
                vctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                p.raised = true;
            }
            if vctx.input(|i| i.key_pressed(egui::Key::Escape))
                || vctx.input(|i| i.viewport().close_requested())
            {
                close = true;
            }
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::none()
                        .fill(CARD)
                        .inner_margin(egui::Margin::symmetric(18.0, 12.0)),
                )
                .show(vctx, |ui| {
            // ---------------- 顶部信息栏
            ui.horizontal(|ui| {
                kind_badge(ui, &p.kind);
                let title = ui.add(
                    egui::Label::new(egui::RichText::new(&p.name).size(15.0).strong().color(INFO))
                        .truncate(),
                );
                if title.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ghost_btn(ui, "×", MUTED).clicked() {
                        close = true;
                    }
                    ui.label(egui::RichText::new(human_size(p.size)).size(11.0).color(FAINT));
                });
            });
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);

            match p.kind.as_str() {
                "image" => {
                    let tex = p.tex.clone();
                    let footer_h = 34.0;
                    let avail = ui.available_size();
                    let h = (avail.y - footer_h - 8.0).clamp(160.0, 520.0);
                    let (rect, resp) = ui.allocate_exact_size(
                        egui::vec2(avail.x.max(320.0), h),
                        egui::Sense::click_and_drag(),
                    );
                    ui.painter().rect_filled(
                        rect.shrink(0.5),
                        14.0,
                        egui::Color32::from_rgb(247, 251, 244),
                    );
                    if let Some(tex) = tex {
                        let tex_size = tex.size_vec2();
                        // 1.0 = 适应窗口；滚轮缩放，拖拽平移，双击复位
                        let fit = (rect.width() / tex_size.x).min(rect.height() / tex_size.y);
                        if resp.hovered() {
                            let scroll = ui.ctx().input(|i| i.raw_scroll_delta.y);
                            if scroll.abs() > 0.01 {
                                p.zoom = (p.zoom * (1.0 + scroll * 0.0015)).clamp(0.2, 12.0);
                            }
                        }
                        let scale = (fit * p.zoom).max(0.001);
                        let drawn = tex_size * scale;
                        let max_x = ((drawn.x - rect.width()) * 0.5).max(0.0);
                        let max_y = ((drawn.y - rect.height()) * 0.5).max(0.0);
                        if resp.dragged() {
                            p.pan += resp.drag_delta();
                        }
                        p.pan.x = p.pan.x.clamp(-max_x, max_x);
                        p.pan.y = p.pan.y.clamp(-max_y, max_y);
                        let img_rect = egui::Rect::from_center_size(rect.center() + p.pan, drawn);
                        ui.painter().with_clip_rect(rect).image(
                            tex.id(),
                            img_rect,
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                            egui::Color32::WHITE,
                        );
                        if resp.double_clicked() {
                            p.zoom = 1.0;
                            p.pan = egui::Vec2::ZERO;
                        }
                        if resp.dragged() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                        } else if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                        }
                    } else {
                        let msg = p.err.clone().unwrap_or_default();
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            msg,
                            egui::FontId::proportional(14.0),
                            CRASHED,
                        );
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if p.img_size.0 > 0 {
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} × {} px · {}",
                                    p.img_size.0,
                                    p.img_size.1,
                                    human_size(p.size)
                                ))
                                .size(11.0)
                                .color(MUTED),
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if tool_btn(ui, "适应").clicked() {
                                p.zoom = 1.0;
                                p.pan = egui::Vec2::ZERO;
                            }
                            if tool_btn(ui, "＋").clicked() {
                                p.zoom = (p.zoom * 1.25).min(12.0);
                            }
                            if tool_btn(ui, "－").clicked() {
                                p.zoom = (p.zoom / 1.25).max(0.2);
                            }
                            ui.label(
                                egui::RichText::new(if (p.zoom - 1.0).abs() < 0.01 {
                                    "适应窗口".to_string()
                                } else {
                                    format!("{:.0}%", p.zoom * 100.0)
                                })
                                .size(11.0)
                                .color(FAINT),
                            );
                            ui.label(
                                egui::RichText::new("滚轮缩放 · 拖拽平移 · 双击复位")
                                    .size(10.0)
                                    .color(FAINT),
                            );
                        });
                    });
                }
                "audio" => {
                    ui.add_space(2.0);
                    // 内容不多，垂直居中一点，别都挤在顶部
                    let top = ((ui.available_height() - 300.0) * 0.42).max(0.0);
                    ui.add_space(top);
                    egui::Frame::none()
                        .fill(ROW)
                        .stroke(egui::Stroke::new(1.0, CARD_STROKE))
                        .rounding(egui::Rounding::same(16.0))
                        .inner_margin(egui::Margin::symmetric(16.0, 14.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let (r, _) = ui
                                    .allocate_exact_size(egui::vec2(58.0, 58.0), egui::Sense::hover());
                                ui.painter().circle_filled(r.center(), 29.0, MINT);
                                ui.painter().circle_stroke(
                                    r.center(),
                                    29.0,
                                    egui::Stroke::new(1.0, CARD_STROKE),
                                );
                                ui.painter().text(
                                    r.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "♪",
                                    egui::FontId::proportional(28.0),
                                    ACCENT_DEEP,
                                );
                                ui.add_space(12.0);
                                ui.vertical(|ui| {
                                    ui.label(
                                        egui::RichText::new(&p.name)
                                            .size(15.0)
                                            .strong()
                                            .color(INFO),
                                    );
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "音频 · {}",
                                            human_size(p.size)
                                        ))
                                        .size(11.0)
                                        .color(MUTED),
                                    );
                                });
                            });
                        });
                    ui.add_space(14.0);

                    let (dur, pos, finished) = match &p.audio {
                        Some(a) => {
                            let d = a.duration().unwrap_or_default();
                            let finished = a.finished();
                            let pos = if finished { d } else { a.pos().min(d) };
                            (d, pos, finished)
                        }
                        None => (Duration::ZERO, Duration::ZERO, false),
                    };
                    let frac = if dur.as_secs_f32() > 0.05 {
                        (pos.as_secs_f32() / dur.as_secs_f32()).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    if let Some(f) = seek_bar(ui, frac, p.audio.is_some() && dur.as_secs_f32() > 0.05)
                    {
                        ctl.seek = Some(f);
                    }
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(fmt_duration(pos)).size(11.0).color(MUTED));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(egui::RichText::new(fmt_duration(dur)).size(11.0).color(MUTED));
                        });
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if tool_btn(ui, "−10 秒").clicked() {
                            ctl.skip = Some(-10);
                        }
                        ui.add_space(4.0);
                        let playing = p.audio.as_ref().map(|a| a.is_playing()).unwrap_or(false);
                        let enabled = p.audio.is_some() && p.err.is_none();
                        if play_pause_button(ui, playing, enabled).clicked() {
                            if finished || p.audio.is_none() {
                                ctl.replay = true;
                            } else {
                                ctl.toggle = true;
                            }
                        }
                        ui.add_space(4.0);
                        if tool_btn(ui, "+10 秒").clicked() {
                            ctl.skip = Some(10);
                        }
                        ui.add_space(12.0);
                        ui.label(egui::RichText::new("音量").size(11.0).color(MUTED));
                        let mut vol = p.volume;
                        if ui
                            .add_sized([110.0, 18.0], egui::Slider::new(&mut vol, 0.0..=1.0).show_value(false))
                            .changed()
                        {
                            ctl.volume = Some(vol);
                        }
                        if finished {
                            ui.add_space(8.0);
                            ui.label(egui::RichText::new("已播放完").size(11.0).color(FAINT));
                        }
                    });
                    if let Some(e) = &p.err {
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(format!("播放失败：{e}")).size(12.0).color(CRASHED),
                        );
                    }
                }
                "video" => {
                    let (dur, pos, paused, eos, verr) = match &p.video {
                        Some(v) => (v.duration(), v.position(), v.paused(), v.eos(), v.error()),
                        None => (0.0, 0.0, true, false, p.err.clone()),
                    };
                    if let Some(v) = &p.video {
                        if let Some(frame) = v.take_frame() {
                            if frame.w > 0 && frame.h > 0 {
                                let img = egui::ColorImage::from_rgba_unmultiplied(
                                    [frame.w as usize, frame.h as usize],
                                    &frame.rgba,
                                );
                                match &mut p.video_tex {
                                    Some(t) if p.video_size == (frame.w, frame.h) => {
                                        t.set(img, egui::TextureOptions::LINEAR);
                                    }
                                    _ => {
                                        p.video_tex = Some(ctx.load_texture(
                                            format!("hc_video:{}", p.name),
                                            img,
                                            egui::TextureOptions::LINEAR,
                                        ));
                                        p.video_size = (frame.w, frame.h);
                                    }
                                }
                            }
                            // 上传完把缓冲还给播放器：不然每帧都要重新分配 3MB 左右，
                            // 60fps 下缺页/内存映射的开销比颜色转换还大
                            v.recycle_frame(frame.rgba);
                        }
                    }
                    let avail = ui.available_size();
                    let vh = (avail.y - 110.0).clamp(180.0, 480.0);
                    let (rect, resp) = ui.allocate_exact_size(
                        egui::vec2(avail.x.max(320.0), vh),
                        egui::Sense::click(),
                    );
                    ui.painter()
                        .rect_filled(rect, 14.0, egui::Color32::from_rgb(13, 20, 16));
                    if let Some(tex) = &p.video_tex {
                        let ts = tex.size_vec2();
                        let s = (rect.width() / ts.x).min(rect.height() / ts.y);
                        let img = egui::Rect::from_center_size(rect.center(), ts * s);
                        ui.painter().image(
                            tex.id(),
                            img,
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                            egui::Color32::WHITE,
                        );
                    } else {
                        let msg = if verr.is_some() {
                            "无法播放这个视频"
                        } else {
                            "正在准备视频…"
                        };
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            msg,
                            egui::FontId::proportional(14.0),
                            MUTED,
                        );
                    }
                    if verr.is_none() {
                        if paused && !eos {
                            let c = rect.center();
                            ui.painter().circle_filled(
                                c,
                                34.0,
                                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 235),
                            );
                            ui.painter().add(egui::Shape::convex_polygon(
                                vec![
                                    c + egui::vec2(-8.0, -14.0),
                                    c + egui::vec2(-8.0, 14.0),
                                    c + egui::vec2(16.0, 0.0),
                                ],
                                ACCENT_DEEP,
                                egui::Stroke::NONE,
                            ));
                        }
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            if eos {
                                ctl.replay = true;
                            } else {
                                ctl.toggle = true;
                            }
                        }
                    }
                    ui.add_space(6.0);
                    let frac = if dur > 0.05 { (pos / dur).clamp(0.0, 1.0) } else { 0.0 };
                    if let Some(f) = seek_bar(ui, frac as f32, p.video.is_some() && dur > 0.05) {
                        ctl.seek = Some(f);
                    }
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(fmt_duration(Duration::from_secs_f64(
                                pos.max(0.0),
                            )))
                            .size(11.0)
                            .color(MUTED),
                        );
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                ui.label(
                                    egui::RichText::new(fmt_duration(Duration::from_secs_f64(
                                        dur.max(0.0),
                                    )))
                                    .size(11.0)
                                    .color(MUTED),
                                );
                                if eos {
                                    ui.add_space(8.0);
                                    ui.label(
                                        egui::RichText::new("已播放完").size(11.0).color(FAINT),
                                    );
                                }
                            },
                        );
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if tool_btn(ui, "−10 秒").clicked() {
                            ctl.skip = Some(-10);
                        }
                        ui.add_space(4.0);
                        let enabled = p.video.is_some() && verr.is_none();
                        if play_pause_button(ui, !paused && !eos, enabled).clicked() {
                            if eos {
                                ctl.replay = true;
                            } else {
                                ctl.toggle = true;
                            }
                        }
                        ui.add_space(4.0);
                        if tool_btn(ui, "+10 秒").clicked() {
                            ctl.skip = Some(10);
                        }
                        ui.add_space(12.0);
                        ui.label(egui::RichText::new("音量").size(11.0).color(MUTED));
                        let mut vol = p.volume;
                        if ui
                            .add_sized(
                                [100.0, 18.0],
                                egui::Slider::new(&mut vol, 0.0..=1.0).show_value(false),
                            )
                            .changed()
                        {
                            ctl.volume = Some(vol);
                        }
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if ghost_btn(ui, "用系统播放器打开", MUTED).clicked() {
                                    open_ext = true;
                                }
                                let tag = if p
                                    .video
                                    .as_ref()
                                    .map(|v| v.has_audio())
                                    .unwrap_or(false)
                                {
                                    "内置播放 · 有声"
                                } else {
                                    "内置播放 · 无音轨"
                                };
                                ui.label(egui::RichText::new(tag).size(10.0).color(FAINT));
                            },
                        );
                    });
                    if let Some(e) = &verr {
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(format!("播放失败：{e}"))
                                .size(12.0)
                                .color(CRASHED),
                        );
                    }
                }
                _ => {
                    ui.label("没有内置预览");
                }
            }
                });
        });

        if close {
            if let Some(a) = &p.audio {
                a.stop();
            }
            return;
        }

        if let Some(f) = ctl.volume {
            p.volume = f;
            if let Some(a) = &p.audio {
                a.set_volume(f);
            }
            if let Some(v) = &p.video {
                v.set_volume(f);
            }
        }
        if p.kind == "video" {
            if let Some(v) = &p.video {
                if let Some(f) = ctl.seek {
                    let d = v.duration();
                    if d > 0.0 {
                        v.seek(f.clamp(0.0, 1.0) as f64 * d);
                    }
                }
                if let Some(skip) = ctl.skip {
                    let d = v.duration();
                    let mut t = v.position() + skip as f64;
                    t = t.max(0.0);
                    if d > 0.0 {
                        t = t.min(d);
                    }
                    v.seek(t);
                }
                if ctl.replay {
                    v.seek(0.0);
                    v.set_paused(false);
                }
                if ctl.toggle {
                    v.toggle();
                }
                if let Some(e) = v.error() {
                    p.err = Some(e);
                }
                if std::env::var("HTTPCORE_PREVIEW_DEBUG").is_ok() {
                    eprintln!(
                        "[preview] pos={:.2} audio={:?} dur={:.2} eos={} paused={} err={:?}",
                        v.position(), v.debug_audio_pos(), v.duration(), v.eos(), v.paused(), p.err
                    );
                }
                // 画面是否还在动，只看送帧序号：以前拿「播放位置停住 2 秒」判片尾，
                // 有音轨时位置由音频推进，一旦解码跟不上就会在第三秒把视频误判成
                // 「已播放完」——声音还在放，画面却停了。
                let seq = v.frame_seq();
                if seq != p.frame_seq {
                    p.frame_seq = seq;
                    p.frame_idle = 0;
                } else {
                    p.frame_idle = p.frame_idle.saturating_add(1);
                }
                if !v.paused() && !v.eos() {
                    // 没新帧就别按 60fps 烧核：降到 5fps 刷新，音频/进度条照常走；
                    // 解码恢复后序号一变立刻回到 60fps。
                    let wait = if p.frame_idle > 90 { 200 } else { 16 };
                    ctx.request_repaint_after(Duration::from_millis(wait));
                }
            }
        } else {
            if let Some(f) = ctl.seek {
                if let Some(a) = &p.audio {
                    let dur = a.duration().unwrap_or_default();
                    let target = dur.mul_f32(f.clamp(0.0, 1.0));
                    if a.finished() {
                        match crate::preview::AudioHandle::play_at(&p.path, Some(target)) {
                            Ok(mut fresh) => {
                                fresh.set_volume(p.volume);
                                p.audio = Some(fresh);
                                p.err = None;
                            }
                            Err(e) => p.err = Some(e),
                        }
                    } else if let Err(e) = a.seek(target) {
                        p.err = Some(e);
                    }
                }
            }
            if ctl.replay {
                match crate::preview::AudioHandle::play_at(&p.path, None) {
                    Ok(mut fresh) => {
                        fresh.set_volume(p.volume);
                        p.audio = Some(fresh);
                        p.err = None;
                    }
                    Err(e) => p.err = Some(e),
                }
            }
            if ctl.toggle {
                if let Some(a) = &p.audio {
                    a.set_playing(!a.is_playing());
                }
            }
            if let Some(skip) = ctl.skip {
                if let Some(a) = &p.audio {
                    let dur = a.duration().unwrap_or_default();
                    let cur = a.pos();
                    let target = if skip < 0 {
                        cur.saturating_sub(Duration::from_secs((-skip) as u64))
                    } else {
                        (cur + Duration::from_secs(skip as u64)).min(dur)
                    };
                    if a.finished() {
                        match crate::preview::AudioHandle::play_at(&p.path, Some(target)) {
                            Ok(mut fresh) => {
                                fresh.set_volume(p.volume);
                                p.audio = Some(fresh);
                                p.err = None;
                            }
                            Err(e) => p.err = Some(e),
                        }
                    } else if let Err(e) = a.seek(target) {
                        p.err = Some(e);
                    }
                }
            }
        }
        if open_ext {
            crate::win::open_path(p.path.to_string_lossy().to_string());
        }
        if p.kind == "audio" && p.audio.as_ref().map(|a| a.is_playing()).unwrap_or(false) {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
        self.preview = Some(p);
    }

    fn draw_notices(&mut self, ctx: &egui::Context) {
        let list = self.st.notices();
        if list.is_empty() {
            return;
        }
        let st = self.st.clone();
        let screen = ctx.screen_rect();
        let mut to_open: Option<String> = None;
        for (i, n) in list.iter().enumerate() {
            let pos = egui::pos2(
                screen.right() - 356.0,
                screen.bottom() - 30.0 - 96.0 * (i as f32 + 1.0),
            );
            let area_id = egui::Id::new(("hc_notice", n.id));
            egui::Area::new(area_id)
                .fixed_pos(pos)
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    egui::Frame::none()
                        .fill(CARD)
                        .stroke(egui::Stroke::new(1.0, CARD_STROKE))
                        .rounding(egui::Rounding::same(14.0))
                        .shadow(egui::epaint::Shadow {
                            offset: egui::vec2(0.0, 6.0),
                            blur: 20.0,
                            spread: 0.0,
                            color: egui::Color32::from_black_alpha(38),
                        })
                        .inner_margin(egui::Margin::symmetric(14.0, 10.0))
                        .show(ui, |ui| {
                            ui.set_width(320.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(&n.title)
                                        .size(13.0)
                                        .strong()
                                        .color(ACCENT_DEEP),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ghost_btn(ui, "×", FAINT).clicked() {
                                            st.dismiss_notice(n.id);
                                        }
                                    },
                                );
                            });
                            ui.label(egui::RichText::new(&n.body).size(12.0).color(INFO));
                            if let Some(p) = &n.path {
                                ui.horizontal(|ui| {
                                    if ghost_btn(ui, "打开文件", ACCENT).clicked() {
                                        // 用内置查看器打开（图片/音频/视频），而不是系统默认程序
                                        to_open = Some(p.clone());
                                        st.dismiss_notice(n.id);
                                    }
                                    if ghost_btn(ui, "打开所在目录", MUTED).clicked() {
                                        if let Some(parent) = std::path::Path::new(p).parent() {
                                            crate::win::open_path(
                                                parent.to_string_lossy().to_string(),
                                            );
                                        }
                                    }
                                });
                            }
                        });
                });
        }
        if let Some(p) = to_open {
            let path = std::path::PathBuf::from(&p);
            let name = path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| p.clone());
            let kind = fsops::kind_of(&path);
            self.open_media(ctx, path, name, kind);
        }
    }

    fn title_bar(&mut self, ctx: &egui::Context) {
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        egui::TopBottomPanel::top("titlebar")
            .exact_height(38.0)
            .frame(
                egui::Frame::none()
                    .fill(egui::Color32::TRANSPARENT)
                    .inner_margin(egui::Margin { left: 22.0, right: 20.0, top: 8.0, bottom: 0.0 }),
            )
            .show(ctx, |ui| {
                let r = ui.max_rect();
                let bs = egui::vec2(34.0, 24.0);
                let gap = 3.0;
                let close_rect = egui::Rect::from_min_size(egui::pos2(r.right() - bs.x, r.top()), bs);
                let max_rect = egui::Rect::from_min_size(egui::pos2(r.right() - bs.x * 2.0 - gap, r.top()), bs);
                let min_rect = egui::Rect::from_min_size(egui::pos2(r.right() - bs.x * 3.0 - gap * 2.0, r.top()), bs);

                let drag_rect = egui::Rect::from_min_max(r.min, egui::pos2(min_rect.left() - 6.0, r.bottom()));
                let drag = ui.interact(drag_rect, egui::Id::new("hc_tb_drag"), egui::Sense::click_and_drag());
                if drag.double_clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                } else if drag.drag_started() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }

                let painter = ui.painter().clone();
                painter.text(
                    egui::pos2(r.left(), r.center().y),
                    egui::Align2::LEFT_CENTER,
                    "HTTPcore",
                    egui::FontId::new(12.5, egui::FontFamily::Proportional),
                    FAINT,
                );

                let resp = ui.interact(min_rect, egui::Id::new("hc_tb_min"), egui::Sense::click());
                if resp.hovered() {
                    painter.rect_filled(min_rect, 7.0, MINT);
                }
                painter.line_segment(
                    [
                        egui::pos2(min_rect.center().x - 5.0, min_rect.center().y),
                        egui::pos2(min_rect.center().x + 5.0, min_rect.center().y),
                    ],
                    egui::Stroke::new(1.4, INFO),
                );
                if resp.clicked() {
                    // 先锁再最小化：从任务栏恢复时一定需要密码，不依赖「是否渲染过最小化帧」
                    self.lock_now();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }

                let resp = ui.interact(max_rect, egui::Id::new("hc_tb_max"), egui::Sense::click());
                if resp.hovered() {
                    painter.rect_filled(max_rect, 7.0, MINT);
                }
                painter.rect_stroke(
                    egui::Rect::from_center_size(max_rect.center(), egui::vec2(10.0, 10.0)),
                    1.5,
                    egui::Stroke::new(1.2, INFO),
                );
                if resp.clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                }

                let resp = ui.interact(close_rect, egui::Id::new("hc_tb_close"), egui::Sense::click());
                if resp.hovered() {
                    painter.rect_filled(close_rect, 7.0, egui::Color32::from_rgb(232, 105, 105));
                }
                let col = if resp.hovered() { egui::Color32::WHITE } else { INFO };
                let c = close_rect.center();
                painter.line_segment(
                    [egui::pos2(c.x - 5.0, c.y - 5.0), egui::pos2(c.x + 5.0, c.y + 5.0)],
                    egui::Stroke::new(1.4, col),
                );
                painter.line_segment(
                    [egui::pos2(c.x + 5.0, c.y - 5.0), egui::pos2(c.x - 5.0, c.y + 5.0)],
                    egui::Stroke::new(1.4, col),
                );
                if resp.clicked() {
                    if self.tray.is_some() {
                        self.hidden = true;
            crate::win::hide_main_window();
                    } else {
                        self.quit = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            });
    }

    fn home(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, cfg: &config::Config, ip: &str) {
        let total_w = ui.available_width();
        let total_h = ui.available_height();
        let left_w = 360.0f32.min(total_w * 0.42).max(300.0);
        // 两列之间除了显式的 add_space，横向布局还会自己加一次 item_spacing。
        let col_gap = 16.0;
        // 内容区右边界：右栏宽度按左栏实际落点算（见下），不能只用 total_w 估。
        let right_edge = ui.max_rect().right();
        ui_dump("home", ui.max_rect());

        ui.horizontal_top(|ui| {
            let left = ui.allocate_ui_with_layout(
                egui::vec2(left_w, total_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    section_card(ui, Icon::Phone, "手机配对", |ui| {
                        let hint = if self.show_pair_info {
                            "6 位字母+数字码，电脑端确认"
                        } else {
                            "配对码已隐藏"
                        };
                        let (_, _, clicked) = hint_with_toggle(
                            ui,
                            hint,
                            if self.show_pair_info { "隐藏" } else { "显示" },
                            ACCENT,
                        );
                        if clicked {
                            self.show_pair_info = !self.show_pair_info;
                        }
                        ui.add_space(6.0);
                        if !self.show_pair_info {
                            egui::Frame::none()
                                .fill(ROW)
                                .stroke(egui::Stroke::new(1.0, CARD_STROKE))
                                .rounding(egui::Rounding::same(12.0))
                                .inner_margin(egui::Margin::symmetric(14.0, 16.0))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.vertical_centered(|ui| {
                                        ui.label(egui::RichText::new("配对码和二维码已隐藏").size(13.0).color(MUTED));
                                        ui.add_space(8.0);
                                        if primary_btn(ui, "显示配对信息").clicked() {
                                            self.show_pair_info = true;
                                        }
                                    });
                                });
                        } else {
                            let pair_code = self.st.pair_code();
                            let ttl = self.st.pair_code_ttl_secs();
                            ui.horizontal(|ui| {
                                let code = ui.label(
                                    egui::RichText::new(&pair_code)
                                        .size(44.0)
                                        .strong()
                                        .color(ACCENT),
                                );
                                ui_dump("pair.code", code.rect);
                                ui.add_space(8.0);
                                ui.vertical(|ui| {
                                    ui.add_space(8.0);
                                    pill(ui, Some(WARN), &format!("{ttl} 秒后自动换码"));
                                    ui.label(egui::RichText::new("旧码 90 秒内仍可用").size(10.0).color(FAINT));
                                });
                            });
                            ui.add_space(4.0);
                            let uri = self.pair_uri();
                            if let Some(tex) = self.qr_texture(ctx, &uri) {
                                // 二维码在卡片里居中：以前贴着左边画，176px 只占卡片
                                // 一半宽，右边留一大块空，看着像内容没排好。
                                ui.allocate_ui_with_layout(
                                    egui::vec2(ui.available_width(), 176.0),
                                    egui::Layout::top_down(egui::Align::Center),
                                    |ui| {
                                        let img = ui.add(
                                            egui::Image::new(&tex)
                                                .fit_to_exact_size(egui::vec2(176.0, 176.0)),
                                        );
                                        ui_dump("pair.qr", img.rect);
                                    },
                                );
                            }
                            ui.add_space(8.0);
                            ui.label(
                                egui::RichText::new("手机 App 扫码或手输配对码。")
                                    .size(11.0)
                                    .color(FAINT),
                            );
                        }
                    });
                },
            );
            ui_dump("home.left", left.response.rect);

            ui.add_space(col_gap);

            // 左栏内容可能比分配的 left_w 多 1–2px（栏内文字/二维码取整），
            // 右栏宽度按「内容区右边界 − 左栏实际右边界 − 间距」算，
            // 不然窗口拖到最小时右栏会顶出内容区（通栏日志也跟着变宽）。
            let right_w = (right_edge
                - left.response.rect.right()
                - ui.spacing().item_spacing.x
                - col_gap)
                .max(280.0);
            let right = ui.allocate_ui_with_layout(
                egui::vec2(right_w, total_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    section_card(ui, Icon::Cloud, "连接地址", |ui| {
                        let v4_url = format!("https://{}:{}", ip, active_listen_port(&self.st, cfg));
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("IPv4").size(11.0).color(MUTED));
                            ui.add_space(2.0);
                            // 默认隐藏：截图/录屏时不会把本机地址和公网入口一起露出去。
                            ui.label(
                                egui::RichText::new(if self.show_lan_addr {
                                    v4_url.clone()
                                } else {
                                    "••••••••••••••••".to_string()
                                })
                                .size(16.0)
                                .color(ACCENT_DEEP),
                            );
                            if ghost_btn(ui, if self.show_lan_addr { "隐藏" } else { "显示" }, MUTED).clicked() {
                                self.show_lan_addr = !self.show_lan_addr;
                            }
                            if ghost_btn(ui, "复制", ACCENT).clicked() {
                                ui.output_mut(|o| o.copied_text = v4_url.clone());
                            }
                        });
                        // 不再显示 IPv6 连接地址：v6 前缀随时会变，对手机连接没有稳定价值，
                        // 也避免概览页把不该公开的地址暴露出去。
                        let fp = self.st.tls_fingerprint();
                        if !fp.is_empty() {
                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new(format!("TLS 证书指纹 {}", fp))
                                    .size(10.0)
                                    .color(FAINT),
                            );
                            ui.label(
                                egui::RichText::new("首次配对校验证书指纹，之后只认这张证书。")
                                    .size(10.0)
                                    .color(FAINT),
                            );
                        }
                        ui.add_space(10.0);
                        // 内网穿透的远程地址（只显示稳定入口：DDNS 域名 / frp；
                        // 直连 IP 和 IPv6 裸地址不再展示/下发，会随网络变化失效）
                        if cfg.tunnel.enabled {
                            let ts = self.st.tunnel().status();
                            let urls: Vec<(String, String)> = crate::tunnel::access_urls(cfg, &ts.ipv6)
                                .into_iter()
                                .filter(|(label, _)| {
                                    crate::tunnel::is_stable_kind(crate::tunnel::endpoint_kind(label))
                                })
                                .collect();
                            if !urls.is_empty() {
                                ui.horizontal(|ui| {
                                    section_title(ui, "远程地址");
                                    ui.add_space(6.0);
                                    if ghost_btn(
                                        ui,
                                        if self.show_remote_addr { "隐藏" } else { "显示" },
                                        MUTED,
                                    )
                                    .clicked()
                                    {
                                        self.show_remote_addr = !self.show_remote_addr;
                                    }
                                });
                                for (label, url) in urls.iter() {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new(label).size(10.0).color(FAINT),
                                        );
                                        ui.label(
                                            egui::RichText::new(if self.show_remote_addr {
                                                url.clone()
                                            } else {
                                                "••••••••••••••••".to_string()
                                            })
                                            .size(12.0)
                                            .color(ACCENT_DEEP),
                                        );
                                        if ghost_btn(ui, "复制", ACCENT).clicked() {
                                            ui.output_mut(|o| o.copied_text = url.clone());
                                        }
                                    });
                                }
                                ui.add_space(6.0);
                            }
                        }
                        section_title(ui, "共享目录");
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&cfg.share_root).size(12.0).color(MUTED),
                                )
                                .truncate(),
                            );
                            if ghost_btn(ui, "打开", ACCENT).clicked() {
                                self.open_path_debounced(cfg.share_root.clone());
                            }
                        });
                    });

                    ui.add_space(14.0);

                    section_card(ui, Icon::Wave, "运行状态", |ui| {
                        let up = self.st.started.elapsed().as_secs();
                        ui.horizontal_wrapped(|ui| {
                            pill(ui, Some(RUNNING), &format!("已运行 {}h {}m", up / 3600, (up % 3600) / 60));
                            pill(ui, None, &format!("消息 {} 条", self.msgs.len()));
                            if self.unread > 0 {
                                pill(ui, Some(CRASHED), &format!("未读 {} 条", self.unread));
                            }
                            pill(ui, None, &format!("设备 {} 台", self.devs.len()));
                            if !self.remote_sessions.is_empty() {
                                pill(ui, Some(CRASHED), "远程控制中");
                            }
                        });
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new(format!("设备指纹（MAC 哈希）{}", self.st.mac_hash))
                                .size(12.0)
                                .color(MUTED),
                        );
                        ui.label(
                            egui::RichText::new("IP 变了也不影响：手机靠 mDNS / UDP 广播找到本机并校验指纹")
                                .size(11.0)
                                .color(FAINT),
                        );
                    });
                    if !self.remote_sessions.is_empty() {
                        ui.add_space(14.0);
                        section_card(ui, Icon::Monitor, "远程控制", |ui| {
                            for s in self.remote_sessions.clone() {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(&s.device)
                                            .size(13.0)
                                            .strong()
                                            .color(INFO),
                                    );
                                    pill(ui, Some(WARN), "正在控制");
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if danger_btn(ui, "断开").clicked() {
                                                self.st.remote.kick(s.id);
                                            }
                                        },
                                    );
                                });
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{} 开始 · {} 帧 / {}",
                                        crate::state::fmt_local(s.started, true, false),
                                        s.frames,
                                        crate::state::fmt_bytes(s.bytes)
                                    ))
                                    .size(10.0)
                                    .color(FAINT),
                                );
                            }
                            ui.add_space(4.0);
                            if tool_btn(ui, "打开远程桌面").clicked() {
                                self.tab = Tab::Services;
                                self.svc_page = SvcPage::Remote;
                            }
                        });
                    }
                },
            );
            ui_dump("home.right", right.response.rect);
        });

        // 最近日志放通栏：日志本身就是长行，挤在 548px 的右栏里只能显示半截；
        // 放到两栏下面刚好把左下角那片空白填掉，两栏高度也齐了（390 / 385）。
        ui.add_space(6.0);
        // 日志默认折叠：展开后固定一个高度内部滚动，不让整页被日志越撑越长。
        let log_box_h = (ui.available_height() - 101.0).clamp(48.0, 220.0);
        collapsible_card(ui, Icon::Doc, "最近日志", "home_logs", false, |ui| {
            let logs = self.st.logs();
            egui::Frame::none()
                .fill(ROW)
                .rounding(egui::Rounding::same(10.0))
                .inner_margin(egui::Margin::same(10.0))
                .show(ui, |ui| {
                    // Frame 的内容宽度默认按内容收缩，日志短的时候右边会空一截，
                    // 看起来像另一个白色卡片；显式撑满卡片可用宽度。
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::vertical()
                        .max_height(log_box_h)
                        // 默认最小滚动区是 64px，会把上面算好的高度顶大、整页多出一条
                        // 滚动条；这里允许它按剩余空间收缩。
                        .min_scrolled_height(0.0)
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            for l in logs.iter().rev().take(80).rev() {
                                ui.label(egui::RichText::new(l).size(11.0).color(MUTED));
                            }
                        });
                });
        });
    }
    fn chat(&mut self, ui: &mut egui::Ui) {
        // 左侧会话列表：每台已配对设备一个聊天框（旧版散消息单独一栏）。
        let online_map = self.st.online_snapshot();
        let rows: Vec<(String, String, bool, usize)> = {
            let mut v: Vec<(String, String, bool, usize)> = self
                .devs
                .iter()
                .map(|d| {
                    let on = online_map.get(&d.token_hash).map(|i| i.conns > 0).unwrap_or(false);
                    (
                        d.token_hash.clone(),
                        d.display_name(),
                        on,
                        self.device_unread(&d.token_hash),
                    )
                })
                .collect();
            let legacy = self.legacy_count();
            if legacy > 0 {
                v.push((LEGACY_CHAT.to_string(), "旧版消息".to_string(), false, self.legacy_unread()));
            }
            v
        };
        let is_legacy = self.chat_dev == LEGACY_CHAT;
        let cur_name = rows
            .iter()
            .find(|r| r.0 == self.chat_dev)
            .map(|r| r.1.clone())
            .unwrap_or_else(|| "未选择设备".to_string());
        let cur_online = rows
            .iter()
            .find(|r| r.0 == self.chat_dev)
            .map(|r| r.2)
            .unwrap_or(false);
        let conv = self.chat_msgs();
        let jobs: Vec<serde_json::Value> = if self.chat_dev.is_empty() || is_legacy {
            Vec::new()
        } else {
            self.push_jobs
                .iter()
                .filter(|j| j["device"].as_str() == Some(self.chat_dev.as_str()))
                .cloned()
                .collect()
        };
        let mut pick: Option<String> = None;
        let clear_btn = !self.chat_dev.is_empty();

        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                section_title(ui, "消息");
                ui.label(
                    egui::RichText::new(format!(
                        "{} 条消息 · {} 个会话",
                        self.msgs.len(),
                        rows.len()
                    ))
                    .size(12.0)
                    .color(FAINT),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if clear_btn
                        && ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new("清空本会话").size(12.0).color(CRASHED),
                                )
                                .fill(egui::Color32::TRANSPARENT)
                                .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(246, 220, 220))),
                            )
                            .clicked()
                    {
                        self.confirm_clear = true;
                    }
                });
            });
            ui.add_space(6.0);
            let body_h = (ui.available_height() - 120.0).max(240.0);

            ui.horizontal_top(|ui| {
                // ---------------- 左：设备会话列表
                // 注意：这里父 Ui 是 horizontal_top 的横向布局！以前直接从父 Ui show Frame，
                // 设备会话就横着排成一排。显式套 ui.vertical，确保每台设备竖着排列。
                egui::Frame::none()
                    .fill(ROW)
                    .rounding(egui::Rounding::same(12.0))
                    .inner_margin(egui::Margin::symmetric(8.0, 8.0))
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.set_width(196.0);
                            ui.set_min_height(body_h);
                            egui::ScrollArea::vertical()
                                .id_salt("chat_dev_list")
                                .max_height(body_h)
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.vertical(|ui| {
                                        if rows.is_empty() {
                                            ui.add_space(10.0);
                                            ui.label(
                                                egui::RichText::new("还没有已配对设备")
                                                    .size(12.0)
                                                    .color(FAINT),
                                            );
                                        }
                                        for (id, name, on, unread) in &rows {
                                            let sel = *id == self.chat_dev;
                                            let resp = egui::Frame::none()
                                                .fill(if sel { MINT } else { egui::Color32::TRANSPARENT })
                                                .rounding(egui::Rounding::same(9.0))
                                                .inner_margin(egui::Margin::symmetric(8.0, 6.0))
                                                .show(ui, |ui| {
                                                    ui.set_width(ui.available_width());
                                                    ui.horizontal(|ui| {
                                                        let dot = if *on { RUNNING } else { FAINT };
                                                        let (r, _) = ui.allocate_exact_size(
                                                            egui::vec2(8.0, 8.0),
                                                            egui::Sense::hover(),
                                                        );
                                                        ui.painter().circle_filled(
                                                            r.center(),
                                                            3.5,
                                                            dot,
                                                        );
                                                        ui.add_space(4.0);
                                                        ui.label(
                                                            egui::RichText::new(name)
                                                                .size(12.5)
                                                                .color(if sel { ACCENT_DEEP } else { INFO }),
                                                        );
                                                        ui.with_layout(
                                                            egui::Layout::right_to_left(egui::Align::Center),
                                                            |ui| {
                                                                if *unread > 0 {
                                                                    pill(
                                                                        ui,
                                                                        Some(ACCENT),
                                                                        &format!("{unread}"),
                                                                    );
                                                                }
                                                            },
                                                        );
                                                    });
                                                    ui.label(
                                                        egui::RichText::new(if *on { "在线" } else { "离线" })
                                                            .size(9.5)
                                                            .color(FAINT),
                                                    );
                                                })
                                                .response
                                                .interact(egui::Sense::click());
                                            if resp.clicked() {
                                                pick = Some(id.clone());
                                            }
                                            ui.add_space(3.0);
                                        }
                                    });
                                });
                        });
                    });
                ui.add_space(10.0);

                // ---------------- 右：会话内容 + 输入
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(&cur_name)
                                .size(15.0)
                                .strong()
                                .color(INFO),
                        );
                        if is_legacy {
                            pill(ui, Some(FAINT), "升级前的消息");
                        } else if !self.chat_dev.is_empty() {
                            if cur_online {
                                pill(ui, Some(RUNNING), "在线");
                            } else {
                                pill(ui, Some(FAINT), "离线（消息会存着，上线后同步）");
                            }
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new(format!("{} 条", conv.len() + jobs.len()))
                                    .size(11.0)
                                    .color(FAINT),
                            );
                        });
                    });
                    ui.add_space(5.0);
                    egui::Frame::none()
                        .fill(ROW)
                        .rounding(egui::Rounding::same(12.0))
                        .inner_margin(egui::Margin::same(10.0))
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .max_height((body_h - 64.0).max(160.0))
                                .stick_to_bottom(true)
                                .id_salt(("chat_scroll", self.chat_dev.clone()))
                                .show(ui, |ui| {
                                    if conv.is_empty() && jobs.is_empty() {
                                        ui.add_space(40.0);
                                        ui.vertical_centered(|ui| {
                                            ui.label(
                                                egui::RichText::new(if is_legacy {
                                                    "这里是升级前的老消息"
                                                } else if self.chat_dev.is_empty() {
                                                    "先选一台已配对设备"
                                                } else {
                                                    "还没有聊天记录"
                                                })
                                                .size(15.0)
                                                .color(MUTED),
                                            );
                                            ui.label(
                                                egui::RichText::new(
                                                    "手机发来的链接、文本、图片，或电脑下发的文件，都会出现在这里",
                                                )
                                                .size(12.0)
                                                .color(FAINT),
                                            );
                                        });
                                    }
                                    let mut items: Vec<(i64, u64, ChatItem)> = Vec::new();
                                    for m in &conv {
                                        items.push((m.ts, m.id, ChatItem::Msg(m.clone())));
                                    }
                                    for j in &jobs {
                                        let ts = j["created"].as_i64().unwrap_or(0);
                                        let id = j["id"].as_u64().unwrap_or(0);
                                        items.push((ts, id, ChatItem::Push(j.clone())));
                                    }
                                    items.sort_by_key(|(ts, id, _)| (*ts, *id));
                                    for (_, _, item) in items {
                                        match item {
                                            ChatItem::Msg(m) => self.bubble(ui, &m),
                                            ChatItem::Push(j) => self.push_bubble(ui, &j),
                                        }
                                    }
                                    let (_, sentinel) =
                                        ui.allocate_space(egui::vec2(ui.available_width(), 1.0));
                                    if self.chat_scroll_bottom {
                                        ui.scroll_to_rect(sentinel, Some(egui::Align::BOTTOM));
                                    }
                                });
                            self.chat_scroll_bottom = false;
                        });

                    ui.add_space(8.0);
                    if is_legacy || self.chat_dev.is_empty() {
                        ui.label(
                            egui::RichText::new(if is_legacy {
                                "旧版消息只读；从左侧选一台设备即可继续聊天。"
                            } else {
                                "选择左侧一台设备后，才能在它的聊天框里发消息 / 下发文件。"
                            })
                            .size(11.0)
                            .color(FAINT),
                        );
                        return;
                    }
                    ui.horizontal(|ui| {
                        // 输入框前的文件按钮：直接挑电脑上的文件/文件夹下发到当前设备
                        let file_btn = ui
                            .menu_button("📎", |ui| {
                                if ui.button("选择文件…").clicked() {
                                    ui.close_menu();
                                    self.chat_pick(false);
                                }
                                if ui.button("选择文件夹…").clicked() {
                                    ui.close_menu();
                                    self.chat_pick(true);
                                }
                            })
                            .response
                            .on_hover_text("把电脑上的文件 / 文件夹下发到这台手机");
                        let _ = file_btn;
                        if self.push_busy {
                            ui.add(egui::Spinner::new().size(14.0).color(ACCENT));
                        }
                        let resp = ui
                            .scope(|ui| {
                                let v = ui.visuals_mut();
                                v.selection.stroke = egui::Stroke::new(1.5, ACCENT);
                                v.widgets.inactive.bg_stroke =
                                    egui::Stroke::new(1.5, egui::Color32::from_rgb(154, 190, 160));
                                v.widgets.hovered.bg_stroke = egui::Stroke::new(1.5, ACCENT);
                                v.widgets.active.bg_stroke = egui::Stroke::new(1.5, ACCENT_DEEP);
                                ui.add_sized(
                                    [ui.available_width() - 96.0, 38.0],
                                    egui::TextEdit::singleline(&mut self.input)
                                        .hint_text("输入消息 / 链接，回车发送")
                                        .background_color(egui::Color32::from_rgb(249, 253, 247))
                                        .margin(egui::vec2(12.0, 9.0)),
                                )
                            })
                            .inner;
                        let enter =
                            resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let send = egui::Button::new(
                            egui::RichText::new("发送").color(egui::Color32::WHITE),
                        )
                        .fill(ACCENT)
                        .rounding(egui::Rounding::same(10.0));
                        if (ui.add_sized([80.0, 38.0], send).clicked() || enter)
                            && !self.input.trim().is_empty()
                        {
                            self.send_pc_text();
                        }
                    });
                });
            });
        });

        if let Some(id) = pick {
            if id != self.chat_dev {
                self.chat_dev = id;
                self.chat_scroll_bottom = true;
            }
        }
        if self.confirm_clear {
            let name = if is_legacy {
                "旧版消息".to_string()
            } else {
                cur_name.clone()
            };
            let mut yes = false;
            let mut no = false;
            with_title_bg(ui.ctx(), TITLE_DANGER_BG, || {
            egui::Window::new("清空这个会话")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ui.ctx(), |ui| {
                    ui.set_width(380.0);
                    ui.label(format!(
                        "将删除与「{name}」的全部聊天记录（文件不受影响），此操作不可撤销。"
                    ));
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        let ok = egui::Button::new(
                            egui::RichText::new("确认清空").color(egui::Color32::WHITE),
                        )
                        .fill(CRASHED);
                        if ui.add_sized([140.0, 34.0], ok).clicked() {
                            yes = true;
                        }
                        if ui.add_sized([140.0, 34.0], egui::Button::new("取消")).clicked() {
                            no = true;
                        }
                    });
                });
            });
            if yes {
                let key = if is_legacy { String::new() } else { self.chat_dev.clone() };
                let n = self.st.clear_messages_for_device(&key);
                self.read_by_dev.remove(&key);
                self.st.log(format!("已清空「{name}」的 {n} 条会话消息"));
                self.confirm_clear = false;
            }
            if no {
                self.confirm_clear = false;
            }
        }
    }

    /// 当前会话的消息（按设备 token_hash 过滤；旧版消息 device_id 为空）。
    fn chat_msgs(&self) -> Vec<Message> {
        if self.chat_dev == LEGACY_CHAT {
            self.msgs
                .iter()
                .filter(|m| m.device_id.is_empty())
                .cloned()
                .collect()
        } else {
            self.msgs
                .iter()
                .filter(|m| !self.chat_dev.is_empty() && m.device_id == self.chat_dev)
                .cloned()
                .collect()
        }
    }

    fn legacy_count(&self) -> usize {
        self.msgs.iter().filter(|m| m.device_id.is_empty()).count()
    }

    fn device_unread(&self, dev: &str) -> usize {
        let read = *self.read_by_dev.get(dev).unwrap_or(&0);
        self.msgs
            .iter()
            .filter(|m| m.from == "android" && m.device_id == dev && m.id > read)
            .count()
    }

    fn legacy_unread(&self) -> usize {
        let read = *self.read_by_dev.get("").unwrap_or(&0);
        self.msgs
            .iter()
            .filter(|m| m.from == "android" && m.device_id.is_empty() && m.id > read)
            .count()
    }

    /// 聊天流里的「文件下发」卡片：排队 / 下载中 / 完成 / 失败 / 已取消，进度实时刷新。
    fn push_bubble(&mut self, ui: &mut egui::Ui, j: &serde_json::Value) {
        let id = j["id"].as_u64().unwrap_or(0);
        let title = j["title"].as_str().unwrap_or("文件");
        let status = j["status"].as_str().unwrap_or("");
        let total = j["total_bytes"].as_u64().unwrap_or(0);
        let done = j["done_bytes"].as_u64().unwrap_or(0);
        let files = j["files"].as_u64().unwrap_or(0);
        let done_files = j["done_files"].as_u64().unwrap_or(0);
        let note = j["note"].as_str().unwrap_or("");
        let created = j["created"].as_i64().unwrap_or(0);
        let (label, color) = match status {
            "queued" => ("排队中（等设备上线）", WARN),
            "pending_consent" => ("等待手机同意", WARN),
            "sent" if done > 0 => ("下载中", ACCENT),
            "sent" => ("已通知手机", ACCENT),
            "done" => ("已完成", RUNNING),
            "partial" => ("部分失败", WARN),
            "failed" => ("失败", CRASHED),
            "cancelled" => ("已取消", FAINT),
            _ => ("处理中", MUTED),
        };
        let cancellable = matches!(status, "queued" | "sent" | "pending_consent");
        let mut cancel = false;
        ui.horizontal(|ui| {
            let pad = (ui.available_width() - 560.0).max(0.0);
            ui.add_space(pad);
            egui::Frame::none()
                .fill(egui::Color32::from_rgb(248, 252, 249))
                .stroke(egui::Stroke::new(1.0, CARD_STROKE))
                .rounding(egui::Rounding::same(14.0))
                .inner_margin(egui::Margin::symmetric(14.0, 9.0))
                .show(ui, |ui| {
                    ui.set_max_width(500.0);
                    ui.set_min_width(270.0);
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("文件下发").size(11.0).color(MUTED));
                            ui.add_space(6.0);
                            pill(ui, Some(color), label);
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if cancellable
                                        && ui
                                            .add(
                                                egui::Button::new(
                                                    egui::RichText::new("取消发送")
                                                        .size(10.0)
                                                        .color(CRASHED),
                                                )
                                                .fill(egui::Color32::from_rgb(253, 242, 242))
                                                .stroke(egui::Stroke::NONE)
                                                .rounding(egui::Rounding::same(8.0)),
                                            )
                                            .clicked()
                                    {
                                        cancel = true;
                                    }
                                    ui.label(
                                        egui::RichText::new(hm(created)).size(10.0).color(FAINT),
                                    );
                                },
                            );
                        });
                        ui.add_space(3.0);
                        ui.label(egui::RichText::new(title).size(13.0).strong().color(INFO));
                        if total > 0 {
                            let frac = (done as f32 / total as f32).clamp(0.0, 1.0);
                            ui.add_space(3.0);
                            ui.add(
                                egui::ProgressBar::new(frac)
                                    .desired_width(230.0)
                                    .show_percentage(),
                            );
                            ui.label(
                                egui::RichText::new(format!(
                                    "{done_files}/{files} 个文件 · {} / {}",
                                    human_size(done),
                                    human_size(total)
                                ))
                                .size(10.0)
                                .color(MUTED),
                            );
                        } else {
                            ui.label(
                                egui::RichText::new(format!("{done_files}/{files} 个文件"))
                                    .size(10.0)
                                    .color(MUTED),
                            );
                        }
                        if !note.is_empty() {
                            ui.label(
                                egui::RichText::new(note.chars().take(160).collect::<String>())
                                    .size(10.0)
                                    .color(FAINT),
                            );
                        }
                    });
                });
        });
        ui.add_space(4.0);
        if cancel {
            match crate::push::cancel(&self.st, id) {
                Ok(()) => {
                    self.st.bump_push();
                    self.st.add_notice(
                        "已取消发送",
                        &format!("任务 #{id}「{title}」已取消"),
                        None,
                    );
                }
                Err(e) => self.st.add_notice("取消失败", &e, None),
            }
        }
    }

    /// 输入框前的文件按钮：挑电脑上的文件/文件夹，直接下发到当前会话对应的设备。
    fn chat_pick(&mut self, folder: bool) {
        if self.chat_dev.is_empty() || self.chat_dev == LEGACY_CHAT {
            self.st.add_notice(
                "先选一台设备",
                "左侧点一台已配对设备，再发文件；旧版消息会话不能下发。",
                None,
            );
            return;
        }
        if self.push_busy {
            return;
        }
        let dev = self.chat_dev.clone();
        let picked: Vec<std::path::PathBuf> = if folder {
            match rfd::FileDialog::new()
                .set_title("选择要下发到手机的文件夹")
                .pick_folder()
            {
                Some(p) => vec![p],
                None => return,
            }
        } else {
            match rfd::FileDialog::new()
                .set_title("选择要下发到手机的文件")
                .pick_files()
            {
                Some(v) if !v.is_empty() => v,
                _ => return,
            }
        };
        let title = if picked.len() == 1 {
            picked[0]
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "文件".into())
        } else {
            format!("{} 项文件", picked.len())
        };
        self.start_push_local(vec![dev], picked, title);
    }

    /// 后台：共享目录内的文件直接用相对路径；目录外的先硬链接/复制到隐藏暂存目录，
    /// 再创建下发任务。几 GB 的文件夹复制不会卡住 UI。
    fn start_push_local(
        &mut self,
        devs: Vec<String>,
        local: Vec<std::path::PathBuf>,
        title: String,
    ) {
        if self.push_busy || local.is_empty() || devs.is_empty() {
            return;
        }
        let st = self.st.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.push_rx = Some(rx);
        self.push_busy = true;
        std::thread::spawn(move || {
            let r = stage_and_push_multi(&st, &devs, &local, &title);
            let _ = tx.send(r);
        });
    }

    fn send_pc_text(&mut self) {
        let text = self.input.trim().to_string();
        if text.is_empty() {
            return;
        }
        if self.chat_dev.is_empty() || self.chat_dev == LEGACY_CHAT {
            self.st.add_notice(
                "先选一台设备",
                "左侧点一台已配对设备，消息才会发进它的聊天框。",
                None,
            );
            return;
        }
        let dev_id = self.chat_dev.clone();
        let dev_name = self
            .devs
            .iter()
            .find(|d| d.token_hash == dev_id)
            .map(|d| d.display_name())
            .unwrap_or_else(|| "手机".to_string());
        self.input.clear();
        let msg = Message {
            id: self.st.db.alloc_msg_id(),
            ts: crate::state::now_ms(),
            from: "pc".into(),
            device: dev_name,
            device_id: dev_id,
            kind: "text".into(),
            text: Some(text),
            file: None,
            push: None,
        };
        self.msgs.push(msg.clone());
        self.msg_len = self.msgs.len();
        self.chat_scroll_bottom = true;
        self.st.push_message(msg);
    }

    fn bubble(&mut self, ui: &mut egui::Ui, m: &Message) {
        let mine = m.from != "android";
        let who = if m.from == "android" {
            // 设备改名/电脑改备注后，历史消息头也显示当前名称。
            let cur = self
                .devs
                .iter()
                .find(|d| {
                    !m.device_id.is_empty() && d.token_hash == m.device_id
                        || m.device_id.is_empty() && d.name == m.device
                })
                .map(|d| d.display_name());
            if let Some(name) = cur.filter(|n| !n.trim().is_empty()) {
                name
            } else if m.device.trim().is_empty() {
                "手机".to_string()
            } else {
                m.device.clone()
            }
        } else if m.from == "pc" {
            "电脑（本机）".to_string()
        } else {
            "系统".to_string()
        };
        ui.horizontal(|ui| {
            if mine {
                let pad = (ui.available_width() - 540.0).max(0.0);
                ui.add_space(pad);
            }
            self.bubble_body(ui, m, &who, mine);
        });
        ui.add_space(4.0);
    }

    fn bubble_body(&mut self, ui: &mut egui::Ui, m: &Message, who: &str, mine: bool) {
        let fill = if mine { ACCENT } else { egui::Color32::WHITE };
        let stroke = if mine {
            egui::Stroke::NONE
        } else {
            egui::Stroke::new(1.0, CARD_STROKE)
        };
        let fg = if mine { egui::Color32::WHITE } else { INFO };
        let sub = if mine {
            egui::Color32::from_rgb(223, 238, 224)
        } else {
            MUTED
        };
        // 双端消息复制：文本复制正文，文件复制共享目录相对路径（与手机端一致）
        let copy_payload = if m.kind == "file" {
            m.file.as_ref().map(|f| f.path.clone()).unwrap_or_default()
        } else {
            m.text.clone().unwrap_or_default()
        };

        egui::Frame::none()
            .fill(fill)
            .stroke(stroke)
            .rounding(egui::Rounding::same(14.0))
            .inner_margin(egui::Margin::symmetric(14.0, 9.0))
            .show(ui, |ui| {
                // Frame 会继承外层的横向布局，这里必须显式竖排
                ui.vertical(|ui| {
                    ui.set_max_width(480.0);
                    ui.set_min_width(240.0);
                    // 头：设备名 + 时间（左）/ 删除（最右）
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(who).size(11.0).color(sub));
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(hm(m.ts)).size(10.0).color(sub));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let del_bg = if mine {
                                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 38)
                            } else {
                                egui::Color32::from_rgb(253, 242, 242)
                            };
                            let del_fg = if mine { egui::Color32::WHITE } else { CRASHED };
                            let del = egui::Button::new(
                                egui::RichText::new("🗑 删除").size(10.0).color(del_fg),
                            )
                            .fill(del_bg)
                            .stroke(if mine {
                                egui::Stroke::NONE
                            } else {
                                egui::Stroke::new(1.0, egui::Color32::from_rgb(246, 220, 220))
                            })
                            .rounding(egui::Rounding::same(8.0));
                            if ui.add(del).clicked() {
                                self.st.delete_message(m.id);
                            }
                            let copy_bg = if mine {
                                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 38)
                            } else {
                                MINT
                            };
                            let copy_fg = if mine { egui::Color32::WHITE } else { ACCENT_DEEP };
                            let copy = egui::Button::new(
                                egui::RichText::new("📋 复制").size(10.0).color(copy_fg),
                            )
                            .fill(copy_bg)
                            .stroke(egui::Stroke::NONE)
                            .rounding(egui::Rounding::same(8.0));
                            if !copy_payload.is_empty()
                                && ui
                                    .add(copy)
                                    .on_hover_text("复制整条消息；正文里先选中几个字再右键，可以只复制选中的内容")
                                    .clicked()
                            {
                                ui.output_mut(|o| o.copied_text = copy_payload.clone());
                            }
                        });
                    });
                    ui.add_space(3.0);

                    match m.kind.as_str() {
                        "file" => {
                            if let Some(f) = &m.file {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(if f.kind == "image" { "图片" } else { "文件" })
                                            .size(11.0)
                                            .color(sub),
                                    );
                                    let p = std::path::PathBuf::from(&self.st.cfg().share_root)
                                        .join(&f.path);
                                    let max_w = (ui.available_width() - 80.0).max(80.0);
                                    if link_label(ui, &f.name, max_w, fg).clicked() {
                                        self.open_media(ui.ctx(), p.clone(), f.name.clone(), &f.kind);
                                    }
                                    ui.label(
                                        egui::RichText::new(human_size(f.size)).size(11.0).color(sub),
                                    );
                                });
                            }
                        }
                        _ => {
                            let t = m.text.clone().unwrap_or_default();
                            // 正文用「只读 TextEdit」而不是 Label：支持鼠标拖选、双击选词、
                            // Ctrl+C，还能从它自己的状态里读出选区——右键菜单才能只复制选中的几个字。
                            // 绿气泡里是白字，选区底色必须压深一点，否则选中了也看不出来。
                            ui.visuals_mut().selection.bg_fill = if mine { ACCENT_DEEP } else { ACCENT };
                            let text_id = egui::Id::new(("msg_text", m.id));
                            let font = egui::FontId::proportional(14.0);
                            let wrap_w = ui.available_width().clamp(80.0, 480.0);
                            let galley = ui.fonts(|f| f.layout(t.clone(), font.clone(), fg, wrap_w));
                            let width = if galley.size().x >= wrap_w - 0.5 {
                                wrap_w
                            } else {
                                galley.size().x.max(1.0).ceil()
                            };
                            let selected_text = |ctx: &egui::Context| -> Option<String> {
                                selected_message_text(ctx, text_id, &t)
                            };
                            // 右键按下之前先把选区记下来：TextEdit 自己会在按下时把选区收成光标。
                            // 只认「当前真有焦点」的那条消息：否则右键别的气泡时，
                            // 它自己留着的旧选区会被当成可见选区复制出来。
                            let right_press = ui.input(|i| i.pointer.secondary_pressed());
                            let focused = ui.memory(|m| m.has_focus(text_id));
                            let right_before = if right_press && focused {
                                egui::TextEdit::load_state(ui.ctx(), text_id)
                                    .and_then(|st| st.cursor.char_range())
                            } else {
                                None
                            };
                            // 菜单可能跨好几帧；一旦 TextEdit 丢焦点，read_state 就不稳了。
                            // 右键按下那一刻把「要复制的文字」本身存进 ctx 临时数据，
                            // 菜单点击时直接用它——不依赖之后还保有选区。
                            let copy_cache = egui::Id::new(("msg_sel_copy", m.id));
                            if right_press && focused {
                                match selected_text(ui.ctx()) {
                                    Some(s) if !s.is_empty() => {
                                        ui.ctx()
                                            .data_mut(|d| d.insert_temp(copy_cache, s));
                                    }
                                    _ => {
                                        ui.ctx().data_mut(|d| d.remove::<String>(copy_cache));
                                    }
                                }
                            }
                            let mut ro = ReadOnlyText(&t);
                            // 版面已经算过一次（用来决定气泡宽度），这里直接复用，
                            // 长聊天记录滚动时不会每条消息都多排版一遍。
                            let mut reuse_galley =
                                |_ui: &egui::Ui, _text: &str, _wrap: f32| galley.clone();
                            let resp = ui.add(
                                egui::TextEdit::multiline(&mut ro)
                                    .id(text_id)
                                    .font(font)
                                    .text_color(fg)
                                    .frame(false)
                                    .margin(egui::Margin::same(0.0))
                                    .desired_width(width)
                                    .desired_rows(1)
                                    .layouter(&mut reuse_galley),
                            );
                            keep_selection_on_right_click(
                                ui.ctx(),
                                text_id,
                                right_before,
                                &resp,
                                ui.input(|i| i.pointer.secondary_pressed()),
                            );
                            // 链接：正文里自动加下划线，悬停变手形，单击直接打开。
                            // 不额外叠交互控件——那样会抢走 TextEdit 的拖选；这里只看
                            // TextEdit 自己的 clicked() + 落点是否在链接矩形里。
                            let link_color = if mine { egui::Color32::WHITE } else { ACCENT_DEEP };
                            let mut links: Vec<(egui::Rect, String)> = Vec::new();
                            for (a, b, url) in link_spans(&t) {
                                for r in link_rects(&galley, resp.rect.min, a, b) {
                                    ui.painter().line_segment(
                                        [
                                            egui::pos2(r.left(), r.bottom() - 1.5),
                                            egui::pos2(r.right(), r.bottom() - 1.5),
                                        ],
                                        egui::Stroke::new(1.0, link_color),
                                    );
                                    links.push((r, url.clone()));
                                }
                            }
                            if let Some(pos) = ui.ctx().pointer_hover_pos() {
                                if links.iter().any(|(r, _)| r.contains(pos)) {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                            }
                            if resp.clicked() {
                                if let Some(pos) = ui.ctx().pointer_interact_pos() {
                                    if let Some((_, url)) = links.iter().find(|(r, _)| r.contains(pos)) {
                                        crate::win::open_path(url.clone());
                                    }
                                }
                            }
                            resp.context_menu(|ui| {
                                let cached: Option<String> =
                                    ui.ctx().data(|d| d.get_temp(copy_cache));
                                let has_sel = cached.as_deref().is_some_and(|s| !s.is_empty());
                                if ui.add_enabled(has_sel, egui::Button::new("复制选中内容")).clicked() {
                                    if let Some(s) = cached {
                                        ui.ctx().copy_text(s);
                                    }
                                    ui.ctx().data_mut(|d| d.remove::<String>(copy_cache));
                                    ui.close_menu();
                                }
                                if ui.button("复制整条消息").clicked() {
                                    ui.ctx().copy_text(t.clone());
                                    ui.ctx().data_mut(|d| d.remove::<String>(copy_cache));
                                    ui.close_menu();
                                }
                            });
                        }
                    }
                });
            });
    }
    fn files(&mut self, ui: &mut egui::Ui) {
        let cfg = self.st.cfg();
        let root = std::path::PathBuf::from(&cfg.share_root);

        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());

            // 分类胶囊
            ui.horizontal_wrapped(|ui| {
                for (k, label) in [
                    ("", "目录"),
                    ("recent", "最近7天"),
                    ("image", "图片"),
                    ("video", "视频"),
                    ("archive", "压缩包"),
                    ("text", "文本"),
                    ("package", "安装包"),
                ] {
                    let on = self.category == k;
                    let btn = egui::Button::new(
                        egui::RichText::new(label)
                            .size(13.0)
                            .color(if on { egui::Color32::WHITE } else { INFO }),
                    )
                    .fill(if on { ACCENT } else { MINT })
                    .stroke(egui::Stroke::NONE)
                    .rounding(egui::Rounding::same(16.0));
                    if ui.add(btn).clicked() {
                        self.category = k.to_string();
                        self.cat_entries.clear();
                        self.cat_rx = None;
                        self.cat_loading = false;
                        self.cat_scan_key.clear();
                        self.selected.clear();
                        self.selecting = false;
                        self.file_dirty = true;
                    }
                }
            });
            ui.add_space(6.0);

            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("搜索").size(12.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut self.search_query)
                        .hint_text("文件名或路径，留空看目录")
                        .desired_width(320.0),
                );
                if !self.search_query.is_empty() && tool_btn(ui, "清空").clicked() {
                    self.search_query.clear();
                    self.search_key.clear();
                }
                ui.label(
                    egui::RichText::new("在共享目录内递归查找，最多 2000 项")
                        .size(11.0)
                        .color(FAINT),
                );
            });
            ui.add_space(4.0);

            ui.horizontal(|ui| {
                if self.category.is_empty() {
                    if !self.file_path.is_empty() && tool_btn(ui, "← 上一级").clicked() {
                        self.file_path = parent_of(&self.file_path);
                        self.selected.clear();
                        self.file_dirty = true;
                    }
                    if tool_btn(ui, "根目录").clicked() {
                        self.file_path.clear();
                        self.selected.clear();
                        self.file_dirty = true;
                    }
                    if tool_btn(ui, "打开共享目录").clicked() {
                        crate::win::open_path(cfg.share_root.clone());
                    }
                    let mut acc = String::new();
                    let segs: Vec<String> = self
                        .file_path
                        .split('/')
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .collect();
                    for seg in segs {
                        if !acc.is_empty() {
                            acc.push('/');
                        }
                        acc.push_str(&seg);
                        let target = acc.clone();
                        if ghost_btn(ui, &seg, ACCENT_DEEP).clicked() {
                            self.file_path = target;
                            self.selected.clear();
                            self.file_dirty = true;
                        }
                    }
                } else {
                    ui.label(
                        egui::RichText::new(format!(
                            "分类：{}",
                            ["recent", "image", "video", "archive", "text", "package"]
                                .iter()
                                .position(|k| *k == self.category)
                                .map(|i| ["最近7天", "图片", "视频", "压缩包", "文本", "安装包"][i])
                                .unwrap_or("其他")
                        ))
                        .size(13.0)
                        .color(MUTED),
                    );
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if tool_btn(ui, "刷新").clicked() {
                        self.file_dirty = true;
                        self.cat_scan_key.clear();
                    }
                    // 排序：只对目录浏览生效（分类/搜索有自己的含义：最近就是按时间）
                    if self.category.is_empty() && self.search_query.trim().is_empty() {
                        let mut sort = self.sort;
                        egui::ComboBox::from_id_salt("file_sort")
                            .selected_text(sort.label())
                            .width(72.0)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut sort, fsops::SortMode::New, "新旧");
                                ui.selectable_value(&mut sort, fsops::SortMode::Size, "大小");
                                ui.selectable_value(&mut sort, fsops::SortMode::Name, "名称");
                            });
                        if sort != self.sort {
                            self.sort = sort;
                            self.selected.clear();
                        }
                        ui.label(egui::RichText::new("排序").size(11.0).color(FAINT));
                    }
                    let grid = file_view_button(ui, FileView::Grid, self.file_view == FileView::Grid)
                        .on_hover_text("平铺视图");
                    if grid.clicked() {
                        self.file_view = FileView::Grid;
                    }
                    let list = file_view_button(ui, FileView::List, self.file_view == FileView::List)
                        .on_hover_text("列表视图");
                    if list.clicked() {
                        self.file_view = FileView::List;
                    }
                    if tool_btn(ui, if self.selecting { "退出多选" } else { "多选" }).clicked() {
                        self.selecting = !self.selecting;
                        if !self.selecting {
                            self.selected.clear();
                        }
                    }
                    ui.label(egui::RichText::new("可把文件或文件夹拖进窗口").size(11.0).color(FAINT));
                });
            });

            if self.selecting {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let listed: Vec<&String> = if !self.search_query.trim().is_empty() {
                        self.search_entries.iter().map(|e| &e.path).collect()
                    } else if self.category.is_empty() {
                        self.entries.iter().map(|e| &e.path).collect()
                    } else {
                        self.cat_entries.iter().map(|e| &e.path).collect()
                    };
                    let all_selected =
                        !listed.is_empty() && listed.iter().all(|p| self.selected.contains(*p));
                    if tool_btn(ui, if all_selected { "取消全选" } else { "全选" }).clicked() {
                        if all_selected {
                            self.selected.clear();
                        } else {
                            self.selected.clear();
                            self.selected.extend(listed.iter().map(|p| (*p).clone()));
                        }
                    }
                    let can_delete = !self.selected.is_empty();
                    ui.add_enabled_ui(can_delete, |ui| {
                        if danger_btn(ui, "删除所选").clicked() {
                            let mut items = Vec::new();
                            let src: &[fsops::Entry] = if !self.search_query.trim().is_empty() {
                                    &self.search_entries
                                } else if self.category.is_empty() {
                                    &self.entries
                                } else {
                                    &self.cat_entries
                                };
                            for e in src {
                                if self.selected.contains(&e.path) {
                                    items.push((e.path.clone(), e.name.clone()));
                                }
                            }
                            if !items.is_empty() {
                                self.confirm_delete = Some(DeleteConfirm { items });
                            }
                        }
                    });
                    // 多选（含文件夹/文件混合）直接下发到手机：不打包，逐文件续传。
                    let push_paths: Vec<String> = self.selected.iter().cloned().collect();
                    let can_push = !push_paths.is_empty();
                    ui.add_enabled_ui(can_push, |ui| {
                        if tool_btn(ui, "下载到设备")
                            .on_hover_text("把选中的文件和文件夹直接下发到已配对手机（不打包）")
                            .clicked()
                        {
                            let has_dir = push_paths.iter().any(|p| root.join(p).is_dir());
                            self.open_push_dialog(
                                push_paths.clone(),
                                format!("{} 项文件", push_paths.len()),
                                has_dir,
                            );
                        }
                    });
                    ui.label(
                        egui::RichText::new(format!("已选 {} 项", self.selected.len()))
                            .size(12.0)
                            .color(MUTED),
                    );
                });
            }
            ui.add_space(4.0);

            let query = self.search_query.trim().to_string();
            if !query.is_empty() {
                let key = format!("{}|{}", query.to_lowercase(), self.st.fs_version());
                if !self.search_loading && self.search_key != key {
                    self.search_key = key;
                    self.start_search_scan();
                }
                if self.search_loading {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0).color(ACCENT));
                        ui.label(egui::RichText::new("正在搜索共享目录…").size(12.0).color(MUTED));
                    });
                }
                if self.search_entries.is_empty() && !self.search_loading {
                    ui.add_space(10.0);
                    ui.label(
                        egui::RichText::new("没有匹配的文件或文件夹")
                            .size(13.0)
                            .color(FAINT),
                    );
                } else {
                    ui.label(
                        egui::RichText::new(format!("搜索「{query}」：{} 项", self.search_entries.len()))
                            .size(11.0)
                            .color(MUTED),
                    );
                    let listed = self.search_entries.clone();
                    self.prune_selection(&listed);
                    self.file_list(ui, &root, &listed, false);
                }
            } else if self.category.is_empty() {
                self.search_key.clear();
                self.search_entries.clear();
                if self.file_dirty {
                    self.file_dirty = false;
                    self.dir_key.clear();
                }
                let key = format!("{}|{:?}|{}", self.file_path, self.sort, self.st.fs_version());
                if !self.dir_loading && self.dir_key != key {
                    self.start_dir_scan();
                }
                if self.dir_loading {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0).color(ACCENT));
                        ui.label(egui::RichText::new("正在读取目录…").size(12.0).color(MUTED));
                    });
                }
                if let Some(err) = self.dir_err.clone() {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(format!("读取目录失败：{err}")).size(12.0).color(CRASHED));
                        if tool_btn(ui, "重试").clicked() {
                            self.dir_key.clear();
                            self.dir_err = None;
                        }
                    });
                }
                let listed = self.entries.clone();
                self.prune_selection(&listed);
                self.file_list(ui, &root, &listed, false);
            } else {
                let key = format!("{}|{}", self.category, self.st.fs_version());
                if !self.cat_loading && self.cat_scan_key != key {
                    self.start_category_scan();
                }
                if self.cat_loading {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0).color(ACCENT));
                        ui.label(egui::RichText::new("正在扫描共享目录…").size(12.0).color(MUTED));
                    });
                }
                let listed = self.cat_entries.clone();
                self.prune_selection(&listed);
                self.file_list(ui, &root, &listed, true);
            }
        });
    }

    fn prune_selection(&mut self, entries: &[fsops::Entry]) {
        if self.selected.is_empty() {
            return;
        }
        let valid: BTreeSet<String> = entries.iter().map(|e| e.path.clone()).collect();
        self.selected.retain(|p| valid.contains(p));
    }

    fn toggle_selected(&mut self, path: &str) {
        if !self.selected.remove(path) {
            self.selected.insert(path.to_string());
        }
    }

    fn activate_entry(
        &mut self,
        ctx: &egui::Context,
        root: &std::path::Path,
        e: &fsops::Entry,
        in_category: bool,
    ) {
        if e.is_dir {
            self.file_path = e.path.clone();
            self.category.clear();
            self.search_query.clear();
            self.search_key.clear();
            self.selected.clear();
            self.file_dirty = true;
        } else {
            self.open_media(ctx, root.join(&e.path), e.name.clone(), &e.kind);
        }
        let _ = in_category;
    }

    fn apply_file_action(
        &mut self,
        ctx: &egui::Context,
        root: &std::path::Path,
        e: &fsops::Entry,
        action: FileMenuAction,
        in_category: bool,
    ) {
        match action {
            FileMenuAction::Open => self.activate_entry(ctx, root, e, in_category),
            FileMenuAction::OpenDir => {
                self.file_path = parent_of(&e.path);
                self.category.clear();
                self.selected.clear();
                self.file_dirty = true;
            }
            FileMenuAction::Props(p) => self.props = Some(p),
            FileMenuAction::Extract => {
                let src = root.join(&e.path);
                let dest = src
                    .parent()
                    .map(|p| p.to_path_buf())
                    .unwrap_or_else(|| root.to_path_buf());
                self.start_extract(src, dest, e.name.clone(), None);
            }
            FileMenuAction::Rename => {
                self.confirm_rename = Some((e.path.clone(), e.name.clone()));
                self.rename_text = e.name.clone();
            }
            FileMenuAction::Select => {
                self.selecting = true;
                self.selected.insert(e.path.clone());
            }
            FileMenuAction::Push => {
                // 多选状态下右键其中一项：把整批选中的都下发，而不是只发右键那一个。
                let paths: Vec<String> =
                    if self.selecting && self.selected.contains(&e.path) && self.selected.len() > 1 {
                        self.selected.iter().cloned().collect()
                    } else {
                        vec![e.path.clone()]
                    };
                let has_dir = paths
                    .iter()
                    .any(|p| root.join(p).is_dir());
                let title = if paths.len() == 1 {
                    e.name.clone()
                } else {
                    format!("{} 项文件", paths.len())
                };
                self.open_push_dialog(paths, title, has_dir);
            }
            FileMenuAction::Delete => {
                self.confirm_delete = Some(DeleteConfirm {
                    items: vec![(e.path.clone(), e.name.clone())],
                });
            }
        }
    }

    /// 打开「下载到设备」设备选择框。没有已配对设备时只提示，不弹空框。
    fn open_push_dialog(&mut self, paths: Vec<String>, title: String, has_dir: bool) {
        if paths.is_empty() {
            return;
        }
        let devs = self.st.devices();
        if devs.is_empty() {
            self.st.add_notice(
                "还没有已配对的设备",
                "先用手机扫码配对，之后在文件右键菜单里就能把文件直接下发到手机。",
                None,
            );
            return;
        }
        let online = self.st.online_snapshot();
        let pick = devs
            .iter()
            .find(|d| online.get(&d.token_hash).map(|i| i.conns > 0).unwrap_or(false))
            .or_else(|| devs.first())
            .map(|d| d.token_hash.clone())
            .unwrap_or_default();
        self.push_devs = vec![pick];
        self.push_ask = Some(PushAsk { paths, title, has_dir });
    }

    /// 后台展开目录并创建任务（可一次下发多台设备）：几万个文件不能让 egui 卡住。
    fn start_push(&mut self, devs: Vec<String>, paths: Vec<String>, title: String) {
        if self.push_busy {
            return;
        }
        let st = self.st.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.push_rx = Some(rx);
        self.push_busy = true;
        std::thread::spawn(move || {
            let r = crate::push::create_multi_with_staging(&st, &devs, &paths, Some(title), "");
            let _ = tx.send(r);
        });
    }

    fn push_modal(&mut self, ctx: &egui::Context) {
        let Some(ask) = self.push_ask.clone() else {
            return;
        };
        let devs = self.st.devices();
        let online = self.st.online_snapshot();
        let mut close = false;
        let mut submit = false;
        with_title_bg(ctx, TITLE_PUSH_BG, || {
        egui::Window::new("下载到设备 · 选择设备")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.label(
                    egui::RichText::new(format!("把「{}」下发到哪台设备？（可多选）", ask.title))
                        .size(16.0)
                        .strong()
                        .color(INFO),
                );
                ui.label(
                    egui::RichText::new(if ask.has_dir {
                        "文件夹会在服务端展开成文件清单，逐文件下载：不打包、不额外占电脑空间。"
                    } else {
                        "文件走断点续传，中途换网络不用从头再来。"
                    })
                    .size(11.0)
                    .color(MUTED),
                );
                ui.add_space(8.0);
                egui::Frame::none()
                    .fill(ROW)
                    .rounding(egui::Rounding::same(10.0))
                    .inner_margin(egui::Margin::symmetric(8.0, 6.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::ScrollArea::vertical()
                            .max_height(220.0)
                            .show(ui, |ui| {
                                for d in &devs {
                                    let is_on = online
                                        .get(&d.token_hash)
                                        .map(|i| i.conns > 0)
                                        .unwrap_or(false);
                                    let sel = self.push_devs.iter().any(|x| x == &d.token_hash);
                                    ui.horizontal(|ui| {
                                        let mut checked = sel;
                                        if themed_checkbox(ui, &mut checked, "") {
                                            if checked {
                                                if !self.push_devs.iter().any(|x| x == &d.token_hash) {
                                                    self.push_devs.push(d.token_hash.clone());
                                                }
                                            } else {
                                                self.push_devs.retain(|x| x != &d.token_hash);
                                            }
                                        }
                                        let shown = d.display_name();
                                        ui.label(
                                            egui::RichText::new(&shown)
                                                .size(13.0)
                                                .color(if sel { ACCENT_DEEP } else { INFO }),
                                        );
                                        if shown != d.name.trim() {
                                            ui.label(
                                                egui::RichText::new(format!("（{}）", d.name))
                                                    .size(10.5)
                                                    .color(FAINT),
                                            );
                                        }
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if is_on {
                                                    pill(ui, Some(ACCENT), "在线");
                                                } else {
                                                    pill(ui, Some(FAINT), "离线");
                                                }
                                            },
                                        );
                                    });
                                    let sub = if is_on {
                                        "现在就能收到，点「下发」立即开始下载".to_string()
                                    } else {
                                        let seen = if d.last_seen > 0 {
                                            format!("，上次在线 {}", short_time(d.last_seen))
                                        } else {
                                            String::new()
                                        };
                                        format!("任务会先排队，设备上线后自动开始{seen}")
                                    };
                                    ui.label(egui::RichText::new(sub).size(10.0).color(FAINT));
                                    ui.add_space(4.0);
                                }
                            });
                    });
                let selected: Vec<&Device> = devs
                    .iter()
                    .filter(|d| self.push_devs.iter().any(|x| x == &d.token_hash))
                    .collect();
                let online_n = selected
                    .iter()
                    .filter(|d| {
                        online
                            .get(&d.token_hash)
                            .map(|i| i.conns > 0)
                            .unwrap_or(false)
                    })
                    .count();
                let offline_n = selected.len().saturating_sub(online_n);
                if !selected.is_empty() {
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(format!(
                            "已选 {} 台：{} 台在线立即开始，{} 台离线排队（每台各自一条任务，同时下发互不阻塞）",
                            selected.len(),
                            online_n,
                            offline_n
                        ))
                        .size(11.0)
                        .color(if offline_n > 0 { WARN } else { MUTED }),
                    );
                }
                if self.push_busy {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0).color(ACCENT));
                        ui.label(
                            egui::RichText::new("正在展开文件夹、生成下载清单…")
                                .size(11.0)
                                .color(MUTED),
                        );
                    });
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.add_space(((ui.available_width() - 300.0) * 0.5).max(0.0));
                    ui.spacing_mut().item_spacing.x = 12.0;
                    let sel_n = selected.len();
                    let go = egui::Button::new(
                        egui::RichText::new(if sel_n == 0 {
                            "请选择设备".to_string()
                        } else if offline_n > 0 {
                            format!("下发到 {} 台（含离线排队）", sel_n)
                        } else {
                            format!("同时下发到 {} 台", sel_n)
                        })
                        .color(egui::Color32::WHITE),
                    )
                    .fill(if offline_n == 0 { ACCENT } else { ACCENT_DEEP })
                    .rounding(egui::Rounding::same(9.0));
                    if ui
                        .add_enabled(!self.push_busy, egui::Button::new("取消"))
                        .clicked()
                    {
                        close = true;
                    }
                    if ui
                        .add_enabled(
                            !self.push_busy && !selected.is_empty(),
                            go.min_size(egui::vec2(190.0, 34.0)),
                        )
                        .clicked()
                    {
                        submit = true;
                    }
                });
            });
        });
        if submit {
            let targets: Vec<(String, String, bool)> = devs
                .iter()
                .filter(|d| self.push_devs.iter().any(|x| x == &d.token_hash))
                .map(|d| {
                    let on = online
                        .get(&d.token_hash)
                        .map(|i| i.conns > 0)
                        .unwrap_or(false);
                    (d.token_hash.clone(), d.display_name(), on)
                })
                .collect();
            if !targets.is_empty() {
                for (_, dev_name, on) in &targets {
                    self.st.log(format!(
                        "准备下发 {} 项到 {}（{}）",
                        ask.paths.len(),
                        dev_name,
                        if *on { "在线" } else { "离线排队" }
                    ));
                }
                self.start_push(
                    targets.into_iter().map(|(id, _, _)| id).collect(),
                    ask.paths.clone(),
                    ask.title.clone(),
                );
                close = true;
            }
        }
        if close {
            self.push_ask = None;
        }
    }

    /// 下发任务停在「等手机同意」时，在电脑端也弹一个醒目的等待窗：
    /// 手机开了「先问我」，用户点了下发后需要知道文件还没开始传、要去手机点允许。
    fn push_consent_modal(&mut self, ctx: &egui::Context) {
        let job = self
            .push_jobs
            .iter()
            .find(|j| {
                j["status"].as_str() == Some("pending_consent")
                    && j["id"]
                        .as_u64()
                        .map(|id| !self.push_consent_dismissed.contains(&id))
                        .unwrap_or(false)
            })
            .cloned();
        let Some(j) = job else { return };
        let id = j["id"].as_u64().unwrap_or(0);
        if id == 0 {
            return;
        }
        if self.push_consent_flash != id {
            self.push_consent_flash = id;
            crate::win::flash_taskbar();
        }
        let title = j["title"].as_str().unwrap_or("文件").to_string();
        let files = j["files"].as_u64().unwrap_or(0);
        let dirs = j["dirs"].as_u64().unwrap_or(0);
        let total = j["total_bytes"].as_u64().unwrap_or(0);
        let dev_token = j["device"].as_str().unwrap_or("").to_string();
        let dev_name = self
            .devs
            .iter()
            .find(|d| d.token_hash == dev_token)
            .map(|d| d.display_name())
            .or_else(|| {
                let n = j["device_name"].as_str().unwrap_or("").trim();
                (!n.is_empty()).then(|| n.to_string())
            })
            .unwrap_or_else(|| "手机".to_string());
        let mut cancel = false;
        let mut dismiss = false;
        let frame = egui::Frame::window(&ctx.style())
            .fill(WARN_BG)
            .stroke(egui::Stroke::new(1.5, WARN))
            .rounding(egui::Rounding::same(18.0));
        egui::Window::new("需要设备同意 · 文件下发")
            .frame(frame)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.vertical_centered(|ui| {
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new("⏳ 等待设备同意")
                            .size(22.0)
                            .strong()
                            .color(WARN_DEEP),
                    );
                    ui.label(
                        egui::RichText::new("文件还没有开始下载")
                            .size(13.0)
                            .color(INFO),
                    );
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(dev_name.clone())
                            .size(22.0)
                            .strong()
                            .color(ACCENT_DEEP),
                    );
                    ui.add_space(6.0);
                    egui::Frame::none()
                        .fill(CARD)
                        .stroke(egui::Stroke::new(1.0, WARN_STROKE))
                        .rounding(egui::Rounding::same(12.0))
                        .inner_margin(egui::Margin::symmetric(14.0, 10.0))
                        .show(ui, |ui| {
                            ui.set_width(360.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    egui::RichText::new(format!("任务 #{id}「{title}」"))
                                        .size(13.0)
                                        .strong()
                                        .color(INFO),
                                );
                                let mut extra = format!("{files} 个文件");
                                if dirs > 0 {
                                    extra.push_str(&format!(" · {dirs} 个文件夹"));
                                }
                                if total > 0 {
                                    extra.push_str(&format!(" · {}", human_size(total)));
                                }
                                ui.label(
                                    egui::RichText::new(extra).size(11.0).color(MUTED),
                                );
                            });
                        });
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(
                            "手机设置了「先问我」：请在手机上点【允许并接收】，\n电脑端收到同意后才会开始传输。",
                        )
                        .size(12.0)
                        .color(INFO),
                    );
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        ui.add_space(((ui.available_width() - 352.0) * 0.5).max(0.0));
                        ui.spacing_mut().item_spacing.x = 12.0;
                        let cancel_btn = egui::Button::new(
                            egui::RichText::new("取消发送")
                                .size(13.0)
                                .strong()
                                .color(CRASHED),
                        )
                        .fill(egui::Color32::from_rgb(253, 242, 242))
                        .stroke(egui::Stroke::new(1.0, CRASHED))
                        .rounding(egui::Rounding::same(10.0));
                        if ui.add_sized([160.0, 36.0], cancel_btn).clicked() {
                            cancel = true;
                        }
                        if ui
                            .add_sized([160.0, 36.0], egui::Button::new("收起（继续等待）"))
                            .clicked()
                        {
                            dismiss = true;
                        }
                    });
                    ui.add_space(2.0);
                });
            });
        if cancel {
            match crate::push::cancel(&self.st, id) {
                Ok(()) => {
                    self.st.bump_push();
                    self.st.add_notice(
                        "已取消发送",
                        &format!("任务 #{id}「{title}」已取消"),
                        None,
                    );
                }
                Err(e) => self.st.add_notice("取消失败", &e, None),
            }
            dismiss = true;
        }
        if dismiss {
            self.push_consent_dismissed.insert(id);
            self.push_consent_flash = 0;
        }
    }

    fn file_list(
        &mut self,
        ui: &mut egui::Ui,
        root: &std::path::Path,
        entries: &[fsops::Entry],
        in_category: bool,
    ) {
        egui::Frame::none()
            .fill(ROW)
            .rounding(egui::Rounding::same(12.0))
            .inner_margin(egui::Margin::symmetric(8.0, 6.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if entries.is_empty() {
                    ui.add_space(16.0);
                    ui.label(
                        egui::RichText::new(if in_category { "这个分类下还没有文件" } else { "目录为空" })
                            .size(13.0)
                            .color(FAINT),
                    );
                    ui.add_space(16.0);
                    return;
                }
                egui::ScrollArea::vertical().max_height(460.0).show(ui, |ui| {
                    match self.file_view {
                        FileView::List => {
                            for e in entries {
                                self.file_row(ui, root, e, in_category);
                                ui.add_space(1.0);
                            }
                        }
                        FileView::Grid => self.file_grid(ui, root, entries, in_category),
                    }
                });
            });
    }

    fn file_row(
        &mut self,
        ui: &mut egui::Ui,
        root: &std::path::Path,
        e: &fsops::Entry,
        in_category: bool,
    ) {
        let selected = self.selected.contains(&e.path);
        let hl = self.search_query.trim().to_string();
        egui::Frame::none()
            .fill(if selected { MINT } else { egui::Color32::TRANSPARENT })
            .rounding(egui::Rounding::same(9.0))
            .inner_margin(egui::Margin::symmetric(10.0, 7.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let mut action: Option<FileMenuAction> = None;
                let mut open_clicked = false;
                let mut open_dir_clicked = false;
                ui.horizontal(|ui| {
                    if self.selecting {
                        let mut checked = selected;
                        if ui.add(egui::Checkbox::without_text(&mut checked)).changed() {
                            self.toggle_selected(&e.path);
                        }
                    }
                    let icon = file_kind_icon(ui, e.is_dir);
                    let name_color = if e.is_dir { ACCENT_DEEP } else { INFO };
                    let max_w = (ui.available_width() - 150.0).max(120.0);
                    let abs = root.join(&e.path);
                    let props = Props {
                        name: e.name.clone(),
                        path: e.path.clone(),
                        is_dir: e.is_dir,
                        size: e.size,
                        mtime: e.mtime,
                        readonly: e.readonly,
                        kind: e.kind.clone(),
                    };
                    let _ = icon.context_menu(|ui| {
                        if let Some(a) = file_context_menu(ui, &abs, &props, in_category) {
                            action = Some(a);
                        }
                    });
                    let name_resp = link_label_hl(ui, &e.name, max_w, name_color, Some(hl.as_str()));
                    let name_clicked = name_resp.clicked();
                    let _ = name_resp.context_menu(|ui| {
                        if let Some(a) = file_context_menu(ui, &abs, &props, in_category) {
                            action = Some(a);
                        }
                    });
                    if icon.clicked() || name_clicked {
                        open_clicked = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if in_category {
                            if tool_btn(ui, "所在目录").clicked() {
                                open_dir_clicked = true;
                            }
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} · {}",
                                    human_size(e.size),
                                    short_time(e.mtime)
                                ))
                                .size(10.0)
                                .color(FAINT),
                            );
                        } else if !e.is_dir {
                            ui.label(
                                egui::RichText::new(human_size(e.size)).size(11.0).color(FAINT),
                            );
                        }
                    });
                });
                if open_clicked {
                    if self.selecting {
                        self.toggle_selected(&e.path);
                    } else {
                        self.activate_entry(ui.ctx(), root, e, in_category);
                    }
                }
                if open_dir_clicked {
                    self.apply_file_action(
                        ui.ctx(),
                        root,
                        e,
                        FileMenuAction::OpenDir,
                        in_category,
                    );
                }
                if let Some(a) = action {
                    self.apply_file_action(ui.ctx(), root, e, a, in_category);
                }
            });
    }

    fn file_grid(
        &mut self,
        ui: &mut egui::Ui,
        root: &std::path::Path,
        entries: &[fsops::Entry],
        in_category: bool,
    ) {
        let avail = ui.available_width().max(300.0);
        let gap = 8.0;
        let min_w = 132.0;
        let cols = (((avail + gap) / (min_w + gap)).floor() as usize).max(1);
        let card_w = ((avail - gap * (cols - 1) as f32) / cols as f32).max(96.0);
        ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
        for chunk in entries.chunks(cols) {
            ui.horizontal(|ui| {
                for e in chunk {
                    self.file_card(ui, root, e, card_w, in_category);
                }
            });
        }
    }

    fn file_card(
        &mut self,
        ui: &mut egui::Ui,
        root: &std::path::Path,
        e: &fsops::Entry,
        w: f32,
        in_category: bool,
    ) {
        let h = 118.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
        let selected = self.selected.contains(&e.path);
        let hovered = ui.rect_contains_pointer(rect);
        let painter = ui.painter();
        painter.rect_filled(
            rect,
            10.0,
            if selected {
                MINT
            } else if hovered {
                ROW_HOVER
            } else {
                CARD
            },
        );
        painter.rect_stroke(
            rect,
            10.0,
            egui::Stroke::new(1.0, if selected { ACCENT } else { CARD_STROKE }),
        );
        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(rect.center().x, rect.top() + 36.0),
            egui::vec2(44.0, 34.0),
        );
        paint_file_icon(ui.painter(), icon_rect, e.is_dir);
        if self.selecting {
            paint_checkbox(
                ui.painter(),
                egui::Rect::from_min_size(
                    egui::pos2(rect.right() - 25.0, rect.top() + 8.0),
                    egui::vec2(17.0, 17.0),
                ),
                selected,
            );
        }
        let text_rect = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 8.0, rect.top() + 58.0),
            egui::pos2(rect.right() - 8.0, rect.bottom() - 6.0),
        );
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(text_rect)
                .layout(egui::Layout::top_down(egui::Align::Center)),
        );
        let hl = self.search_query.trim().to_string();
        let name_color = if e.is_dir { ACCENT_DEEP } else { INFO };
        child.add(
            egui::Label::new(highlight_job(&e.name, &hl, 12.0, name_color, w - 16.0))
                .truncate(),
        );
        child.add_space(2.0);
        child.label(
            egui::RichText::new(if e.is_dir { "文件夹".to_string() } else { human_size(e.size) })
                .size(10.0)
                .color(FAINT),
        );

        let resp = ui.interact(rect, ui.id().with(("file_card", &e.path)), egui::Sense::click());
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let abs = root.join(&e.path);
        let props = Props {
            name: e.name.clone(),
            path: e.path.clone(),
            is_dir: e.is_dir,
            size: e.size,
            mtime: e.mtime,
            readonly: e.readonly,
            kind: e.kind.clone(),
        };
        let mut action: Option<FileMenuAction> = None;
        let _ = resp.context_menu(|ui| {
            if let Some(a) = file_context_menu(ui, &abs, &props, in_category) {
                action = Some(a);
            }
        });
        if resp.clicked() {
            if self.selecting {
                self.toggle_selected(&e.path);
            } else {
                self.activate_entry(ui.ctx(), root, e, in_category);
            }
        }
        if let Some(a) = action {
            self.apply_file_action(ui.ctx(), root, e, a, in_category);
        }
    }

    // ---------------------------------------------------------------- 远程桌面权限

    /// 修改远程控制权限（设备勾选或总开关）。界面密码开启时必须先验证密码：
    /// 这是防止「有人临时坐在电脑前把手机放进来」的关键一步。
    fn request_remote_change(&mut self, ask: RemoteAsk) {
        let cfg = self.st.cfg();
        if cfg.ui_lock.enabled && !cfg.ui_lock.hash.is_empty() {
            self.remote_pw.clear();
            self.remote_pw_err.clear();
            self.remote_pw_focus = true;
            self.remote_ask = Some(ask);
        } else {
            self.apply_remote_change(ask);
        }
    }

    fn apply_remote_change(&mut self, ask: RemoteAsk) {
        match ask {
            RemoteAsk::Global(allow) => {
                let mut c = self.st.cfg();
                c.remote.enabled = allow;
                match c.save() {
                    Ok(_) => {
                        self.st.set_cfg(c);
                        self.remote_cfg.enabled = allow;
                        if !allow {
                            self.st.remote.kick_all();
                        }
                        let msg = if allow {
                            "远程桌面已开启（仍需要每台设备单独勾选允许远程控制）".to_string()
                        } else {
                            "远程桌面已关闭：所有远程会话已断开".to_string()
                        };
                        self.st.log(&msg);
                        self.remote_msg = Some((true, msg));
                    }
                    Err(e) => self.remote_msg = Some((false, format!("保存失败：{e}"))),
                }
            }
            RemoteAsk::Device { token_hash, name, allow } => {
                match self.st.db.get_device(&token_hash) {
                    Ok(Some(mut d)) => {
                        d.remote_allowed = allow;
                        match self.st.db.put_device(&token_hash, &d) {
                            Ok(_) => {
                                if !allow {
                                    for s in self.st.remote.list() {
                                        if s.token_hash == token_hash {
                                            self.st.remote.kick(s.id);
                                        }
                                    }
                                }
                                self.st.bump_devices();
                                self.devs = self.st.devices();
                                let msg = if allow {
                                    format!("已允许「{name}」远程控制这台电脑")
                                } else {
                                    format!("已禁止「{name}」远程控制；正在进行的会话已断开")
                                };
                                self.st.log(&msg);
                                self.remote_msg = Some((true, msg));
                            }
                            Err(e) => {
                                self.st.log(format!("保存设备远程权限失败：{e}"));
                                self.remote_msg = Some((false, format!("保存失败：{e}")));
                            }
                        }
                    }
                    _ => {
                        self.remote_msg = Some((false, "设备已不存在，请刷新设备列表".into()));
                    }
                }
            }
            RemoteAsk::Audio { token_hash, name, allow } => {
                match self.st.db.get_device(&token_hash) {
                    Ok(Some(mut d)) => {
                        d.audio_allowed = allow;
                        match self.st.db.put_device(&token_hash, &d) {
                            Ok(_) => {
                                self.st.bump_devices();
                                self.devs = self.st.devices();
                                // 正在听声音的会话不必踢掉：服务端每 10 秒复核一次权限，
                                // 到点会自己停掉音频采集；手机端也会收到提示。
                                let msg = if allow {
                                    format!("已允许「{name}」共享这台电脑的声音")
                                } else {
                                    format!("已禁止「{name}」共享声音；正在播放的会话会立即静音")
                                };
                                self.st.log(&msg);
                                self.remote_msg = Some((true, msg));
                            }
                            Err(e) => {
                                self.st.log(format!("保存设备音频权限失败：{e}"));
                                self.remote_msg = Some((false, format!("保存失败：{e}")));
                            }
                        }
                    }
                    _ => {
                        self.remote_msg = Some((false, "设备已不存在，请刷新设备列表".into()));
                    }
                }
            }
        }
    }

    fn remote_pw_modal(&mut self, ctx: &egui::Context) {
        let Some(ask) = self.remote_ask.clone() else {
            return;
        };
        let target = match &ask {
            RemoteAsk::Global(true) => "开启远程桌面总开关".to_string(),
            RemoteAsk::Global(false) => "关闭远程桌面总开关".to_string(),
            RemoteAsk::Device { allow: true, name, .. } => {
                format!("允许「{name}」远程控制")
            }
            RemoteAsk::Device { allow: false, .. } => "禁止设备远程控制".to_string(),
            RemoteAsk::Audio { allow: true, name, .. } => {
                format!("允许「{name}」共享这台电脑的声音")
            }
            RemoteAsk::Audio { allow: false, .. } => "禁止设备共享电脑声音".to_string(),
        };
        let mut close = false;
        let mut submit = false;
        egui::Window::new("验证界面密码")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(390.0);
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(format!("要{target}，请先输入服务端界面密码。"))
                        .size(13.0)
                        .color(INFO),
                );
                ui.label(
                    egui::RichText::new("远程控制权限不会因为知道配对码就自动开放。")
                        .size(11.0)
                        .color(MUTED),
                );
                ui.add_space(10.0);
                let resp = password_input(ui, &mut self.remote_pw, 390.0, "界面密码");
                if self.remote_pw_focus {
                    resp.request_focus();
                    self.remote_pw_focus = false;
                }
                if !self.remote_pw_err.is_empty() {
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(&self.remote_pw_err).size(11.0).color(CRASHED));
                }
                ui.add_space(12.0);
                submit = resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.horizontal(|ui| {
                    if primary_btn(ui, "确认").clicked() {
                        submit = true;
                    }
                    if tool_btn(ui, "取消").clicked() {
                        close = true;
                    }
                });
            });
        if submit {
            let cfg = self.st.cfg();
            if cfg.ui_lock.verify(&self.remote_pw) {
                self.apply_remote_change(ask);
                close = true;
            } else {
                self.remote_pw_err = "界面密码不对".into();
                self.remote_pw_focus = true;
                self.st.log("远程控制权限修改：界面密码验证失败");
            }
        }
        if close {
            self.remote_ask = None;
            self.remote_pw.clear();
            self.remote_pw_err.clear();
        }
    }

    fn devices(&mut self, ui: &mut egui::Ui) {
        match self.dev_page {
            DevPage::Paired => self.devices_paired(ui),
            DevPage::Blocked => self.devices_blocked(ui),
        }
    }

    fn devices_paired(&mut self, ui: &mut egui::Ui) {
        // 一次读出摘要，别在每台设备的每一帧里重复扫表（设备多时会明显拖慢界面）。
        let push_metas = self.st.db.push_metas().unwrap_or_default();
        section_card(ui, Icon::Phone, "已配对设备", |ui| {
            ui.label(
                egui::RichText::new("删除设备才会让令牌失效；远程控制需逐台勾选允许。")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add_space(8.0);
            if let Some((ok, msg)) = &self.remote_msg {
                ui.label(
                    egui::RichText::new(msg)
                        .size(11.0)
                        .color(if *ok { ACCENT_DEEP } else { CRASHED }),
                );
                ui.add_space(4.0);
            }
            if self.devs.is_empty() {
                ui.label(egui::RichText::new("暂无设备").size(13.0).color(FAINT));
            }
            for d in self.devs.clone() {
                flat_card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        // 显示优先级：电脑端备注 > 设备自定义名称 > 手机上报的型号名。
                        let shown = d.display_name();
                        ui.label(egui::RichText::new(&shown).size(15.0).strong().color(INFO));
                        if shown != d.name.trim() {
                            ui.label(
                                egui::RichText::new(format!("（型号 {}）", d.name))
                                    .size(11.0)
                                    .color(FAINT),
                            );
                        }
                        if !d.custom_name.trim().is_empty() {
                            pill(ui, Some(ACCENT), "自定义名称");
                        }
                        let online = self.st.is_online(&d.token_hash);
                        if d.manual_disconnect {
                            // 手动断开不是普通掉线：配对保留，服务端拒绝连接，必须手动重新连接。
                            pill(ui, Some(WARN), "手动断开");
                        } else if online {
                            pill(ui, Some(ACCENT), "在线");
                        } else {
                            pill(ui, Some(FAINT), "离线");
                        }
                        let push_pending = push_metas
                            .iter()
                            .filter(|m| {
                                m.device == d.token_hash
                                    && matches!(
                                        m.status.as_str(),
                                        "queued" | "sent" | "pending_consent"
                                    )
                            })
                            .count();
                        if push_pending > 0 {
                            pill(ui, Some(WARN), &format!("待下发 {push_pending}"));
                        }
                        if d.blocked {
                            pill(ui, Some(CRASHED), "已拉黑");
                        }
                        if !d.client_key.is_empty() {
                            pill(ui, Some(RUNNING), "请求签名");
                        }
                        ui.label(
                            egui::RichText::new(if d.last_ip.is_empty() { "—" } else { &d.last_ip })
                                .size(11.0)
                                .color(FAINT),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if danger_btn(ui, "删除").clicked() {
                                self.confirm_revoke = Some(d.clone());
                            }
                            if d.manual_disconnect {
                                if tool_btn(ui, "允许连接").clicked() {
                                    let mut nd = d.clone();
                                    nd.manual_disconnect = false;
                                    match self.st.db.put_device(&d.token_hash, &nd) {
                                        Ok(_) => {
                                            self.st.bump_devices();
                                            self.devs = self.st.devices();
                                            crate::peer::broadcast_update(&self.st);
                                            self.st.log(format!(
                                                "已允许 {} 重新连接（清除手动断开标志）",
                                                d.display_name()
                                            ));
                                        }
                                        Err(e) => self.st.log(format!("保存设备状态失败: {e}")),
                                    }
                                }
                            } else if tool_btn(ui, "断开连接").clicked() {
                                let mut nd = d.clone();
                                nd.manual_disconnect = true;
                                match self.st.db.put_device(&d.token_hash, &nd) {
                                    Ok(_) => {
                                        for s in self.st.remote.list() {
                                            if s.token_hash == d.token_hash {
                                                self.st.remote.kick(s.id);
                                            }
                                        }
                                        // ws_loop 会先推 manual_disconnect 再断开，App 不会自动重连。
                                        self.st.kick(&d.token_hash);
                                        self.st.bump_devices();
                                        self.devs = self.st.devices();
                                        crate::peer::broadcast_update(&self.st);
                                        self.st.log(format!(
                                            "已手动断开 {} 的连接（配对信息保留，需手动重新连接）",
                                            d.display_name()
                                        ));
                                    }
                                    Err(e) => self.st.log(format!("保存设备状态失败: {e}")),
                                }
                            }
                            // 按钮颜色已经区分了「危险 / 恢复」，不再依赖 emoji（字体缺字形会变方块）
                            let label = if d.blocked { "解除拉黑" } else { "拉黑" };
                            if tool_btn(ui, label).clicked() {
                                let mut nd = d.clone();
                                nd.blocked = !d.blocked;
                                let _ = self.st.db.put_device(&d.token_hash, &nd);
                                if nd.blocked {
                                    let _ = self.st.db.put_block(&crate::db::BlockEntry {
                                        key: d.token_hash.clone(),
                                        kind: "token".into(),
                                        note: d.display_name(),
                                        created: crate::state::now_ms(),
                                    });
                                } else {
                                    let _ = self.st.db.remove_block(&d.token_hash);
                                }
                                crate::peer::broadcast_update(&self.st);
                                self.st.bump_devices();
                                self.devs = self.st.devices();
                            }
                            ui.label(
                                egui::RichText::new(format!("最后在线 {}", hm(d.last_seen)))
                                    .size(11.0)
                                    .color(FAINT),
                            );
                        });
                    });
                    let has_session = self
                        .remote_sessions
                        .iter()
                        .any(|s| s.token_hash == d.token_hash);
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        let mut allow = d.remote_allowed;
                        if themed_checkbox(ui, &mut allow, "允许远程控制") {
                            self.request_remote_change(RemoteAsk::Device {
                                token_hash: d.token_hash.clone(),
                                name: d.display_name(),
                                allow: !d.remote_allowed,
                            });
                        }
                        if has_session {
                            pill(ui, Some(WARN), "正在被远程控制");
                        }
                        if has_session {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if danger_btn(ui, "断开远程").clicked() {
                                        for s in self.st.remote.list() {
                                            if s.token_hash == d.token_hash {
                                                self.st.remote.kick(s.id);
                                            }
                                        }
                                        self.st.log(format!("已断开 {} 的远程会话", d.display_name()));
                                    }
                                },
                            );
                        }
                    });
                    // 声音权限单独一行：和「允许远程控制」并排会把设备页挤爆，
                    // 而且这两项是独立的开关（能看画面不代表能听声音）。
                    ui.add_space(1.0);
                    ui.horizontal(|ui| {
                        let mut audio = d.audio_allowed;
                        if themed_checkbox(ui, &mut audio, "允许共享远程设备音频") {
                            self.request_remote_change(RemoteAsk::Audio {
                                token_hash: d.token_hash.clone(),
                                name: d.display_name(),
                                allow: !d.audio_allowed,
                            });
                        }
                    });
                    // 下发开关在手机端设置里，电脑端只显示当前策略（不提供改的按钮，
                    // 免得「电脑能替手机决定要不要先问自己」这种说不通的权限方向）。
                    ui.add_space(1.0);
                    ui.horizontal(|ui| {
                        if d.push_auto {
                            pill(ui, Some(RUNNING), "电脑可直接下发文件");
                        } else {
                            pill(ui, Some(WARN), "下发文件需手机同意");
                        }
                        ui.label(
                            egui::RichText::new("可在手机「设置 → 传输与存储」修改")
                                .size(10.5)
                                .color(FAINT),
                        );
                    });
                    ui.add_space(1.0);
                    ui.horizontal(|ui| {
                        if d.announce {
                            pill(ui, Some(RUNNING), "已通告此设备");
                            if d.accept_files {
                                pill(ui, Some(ACCENT), "可收设备文件");
                            } else {
                                pill(ui, None, "只收消息");
                            }
                        } else {
                            pill(ui, None, "未通告（不参与设备互聊）");
                        }
                        ui.label(
                            egui::RichText::new("可在手机「设置 → 设备互聊」修改")
                                .size(10.5)
                                .color(FAINT),
                        );
                    });
                    if let Some(mac) = &d.mac_hash {
                        ui.label(egui::RichText::new(format!("指纹 {mac}")).size(11.0).color(FAINT));
                    }
                    if let Some((tok, ok, msg)) = &self.dev_name_msg {
                        if tok == &d.token_hash {
                            ui.label(
                                egui::RichText::new(msg)
                                    .size(11.0)
                                    .color(if *ok { ACCENT_DEEP } else { CRASHED }),
                            );
                        }
                    }
                    // 设备备注：电脑端可单独改；显示优先级：备注 > 设备自定义名称 > 型号名。
                    let editing = self
                        .dev_remark
                        .as_ref()
                        .map(|(t, _)| t == &d.token_hash)
                        .unwrap_or(false);
                    if editing {
                        let mut buf = self
                            .dev_remark
                            .as_ref()
                            .map(|(_, b)| b.clone())
                            .unwrap_or_default();
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("备注").size(11.0).color(MUTED));
                            let resp = text_input(ui, &mut buf, 260.0, "例如：大肥鱼的手机");
                            if resp.changed() {
                                self.dev_remark = Some((d.token_hash.clone(), buf.clone()));
                            }
                            let enter = resp.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            if tool_btn(ui, "保存").clicked() || enter {
                                let mut nd = d.clone();
                                nd.remark = buf.trim().to_string();
                                match self.st.db.put_device(&d.token_hash, &nd) {
                                    Ok(_) => {
                                        self.dev_remark = None;
                                        self.st.bump_devices();
                                        self.devs = self.st.devices();
                                        crate::peer::broadcast_update(&self.st);
                                        self.dev_name_msg = Some((
                                            d.token_hash.clone(),
                                            true,
                                            "备注已保存（有备注时优先显示备注）".to_string(),
                                        ));
                                        self.st.log(format!(
                                            "设备备注已更新：{} -> {}",
                                            d.base_name(),
                                            if nd.remark.is_empty() { "（清空）" } else { &nd.remark }
                                        ));
                                    }
                                    Err(e) => self.st.log(format!("保存设备备注失败: {e}")),
                                }
                            }
                            if tool_btn(ui, "取消").clicked() {
                                self.dev_remark = None;
                            }
                        });
                    } else {
                        ui.horizontal(|ui| {
                            if tool_btn(
                                ui,
                                if d.remark.trim().is_empty() { "加备注" } else { "改备注" },
                            )
                            .clicked()
                            {
                                self.dev_remark = Some((d.token_hash.clone(), d.remark.clone()));
                            }
                        });
                    }
                });
                ui.add_space(6.0);
            }

            // 正在下发/排队中的任务：显示在线状态之外的「下发」进度，并允许电脑端取消。
            let active: Vec<serde_json::Value> = crate::push::list(&self.st, None)
                .into_iter()
                .filter(|j| {
                    matches!(
                        j["status"].as_str(),
                        Some("queued") | Some("sent") | Some("pending_consent")
                    )
                })
                .collect();
            if !active.is_empty() {
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new("下载到设备（进行中）")
                        .size(13.0)
                        .strong()
                        .color(ACCENT_DEEP),
                );
                for j in active {
                    let id = j["id"].as_u64().unwrap_or(0);
                    let status = j["status"].as_str().unwrap_or("");
                    let title = j["title"].as_str().unwrap_or("");
                    let device_name = j["device_name"].as_str().unwrap_or("");
                    let files = j["files"].as_u64().unwrap_or(0);
                    flat_card().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!("#{id} {title}"))
                                    .size(12.0)
                                    .color(INFO),
                            );
                            ui.label(
                                egui::RichText::new(format!("→ {device_name} · {files} 个文件"))
                                    .size(11.0)
                                    .color(MUTED),
                            );
                            pill(
                                ui,
                                Some(match status {
                                    "sent" => ACCENT,
                                    "pending_consent" => WARN,
                                    _ => FAINT,
                                }),
                                match status {
                                    "sent" => "等待手机下载",
                                    "pending_consent" => "等待手机同意",
                                    _ => "排队中",
                                },
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if tool_btn(ui, "取消").clicked() {
                                        match crate::push::cancel(&self.st, id) {
                                            Ok(_) => self.st.add_notice(
                                                "已取消下发",
                                                &format!("任务 #{id}「{title}」已取消"),
                                                None,
                                            ),
                                            Err(e) => self.st.add_notice("取消失败", &e, None),
                                        }
                                    }
                                },
                            );
                        });
                    });
                    ui.add_space(4.0);
                }
            }
        });
    }

    fn devices_blocked(&mut self, ui: &mut egui::Ui) {
        section_card(ui, Icon::Ban, "黑名单", |ui| {
            let blocks = self.st.db.blocks().unwrap_or_default();
            ui.label(
                egui::RichText::new("命中的令牌或 IP 会被直接拒绝。")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add_space(6.0);
            if blocks.is_empty() {
                ui.label(egui::RichText::new("暂无条目").size(12.0).color(FAINT));
            }
            for b in blocks {
                flat_card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!("[{}] {}", b.kind, b.key))
                                .size(12.0)
                                .color(MUTED),
                        );
                        if !b.note.is_empty() {
                            ui.label(egui::RichText::new(&b.note).size(11.0).color(FAINT));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if danger_btn(ui, "移除").clicked() {
                                let _ = self.st.db.remove_block(&b.key);
                                self.st.log(format!("黑名单移除 {}", b.key));
                            }
                        });
                    });
                });
                ui.add_space(6.0);
            }
        });
    }

    // ---------------------------------------------------------------- 内网穿透

    fn save_tunnel(&mut self) -> bool {
        let mut c = self.st.cfg();
        let old = c.tunnel.clone();
        let mut t = self.tun.clone();
        // 运行时字段（上次成功地址/时间）由后台线程维护，别被 UI 的旧副本覆盖。
        t.direct.ddns.last_ip = old.direct.ddns.last_ip.clone();
        t.direct.ddns.last_ok_ms = old.direct.ddns.last_ok_ms;
        if !t.direct.ddns.use_https && t.direct.ddns.provider == "cloudflare" {
            t.direct.ddns.use_https = true;
        }
        if t.direct.ddns.interval_secs < 30 {
            t.direct.ddns.interval_secs = 300;
        }
        if t.direct.ddns.poll_ms < 500 {
            t.direct.ddns.poll_ms = 2000;
        }
        for tun in &mut t.frp.tunnels {
            tun.normalize();
        }
        // 文件服务连接必须存在且唯一：用户删不掉，但手改配置/老配置可能没有，
        // 保存时补回来，免得手机端在 frp 线路上没有入口。
        t.frp.ensure_file_tunnel(c.port);
        let want_frp = t.frp_on();
        c.tunnel = t.clone();
        match c.save() {
            Ok(_) => {
                self.st.set_cfg(c);
                self.tun = t;
                crate::tunnel::poke(&self.st, "穿透配置已应用");
                // 穿透开关决定了要不要接管防火墙：需要时才请求一次授权。
                if crate::firewall::needs_apply(&self.st) {
                    crate::firewall::apply_now(&self.st);
                } else if crate::firewall::needs_remove(&self.st) {
                    crate::firewall::remove_now(&self.st);
                }
                if want_frp {
                    if crate::tunnel::frp_running(&self.st) {
                        crate::tunnel::stop_frp(&self.st);
                    }
                    match crate::tunnel::start_frp(&self.st) {
                        Ok(pid) => {
                            self.tun_msg = Some((true, format!("已保存并启动 frpc（pid {pid}）")));
                        }
                        Err(e) => {
                            self.tun_msg = Some((false, format!("已保存，但 frp 启动失败：{e}")));
                            self.st.log(format!("frp 启动失败：{e}"));
                        }
                    }
                } else {
                    if crate::tunnel::frp_running(&self.st) {
                        crate::tunnel::stop_frp(&self.st);
                    }
                    self.tun_msg = Some((true, "已保存并应用".into()));
                }
                true
            }
            Err(e) => {
                self.tun_msg = Some((false, format!("保存失败: {e}")));
                false
            }
        }
    }

    fn tunnel_page(&mut self, ui: &mut egui::Ui, cfg: &config::Config) {
        // 第一次打开穿透页时自动枚举一次，用户不用先点「检测」。
        if !self.tun_auto_detected {
            self.tun_auto_detected = true;
            if let Ok(c) = crate::tunnel::detect_ipv6_now(&self.st) {
                self.tun_ipv6 = c;
            }
        }
        let status = self.st.tunnel().status();
        match self.tun_page {
            TunPage::Overview => self.tunnel_overview(ui, cfg, &status),
            TunPage::Direct => self.tunnel_direct(ui, cfg, &status),
            TunPage::Frp => self.tunnel_frp(ui, cfg, &status),
            TunPage::Nginx => self.svc_nginx(ui, cfg),
            TunPage::Cert => self.tunnel_cert(ui),
        }
    }

    fn tunnel_overview(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &config::Config,
        status: &crate::tunnel::TunnelStatus,
    ) {
        let saved = cfg.tunnel.clone();
        // ---------------- 总开关：整页只有这一个，放在最上面
        section_card(ui, Icon::Cloud, "内网穿透", |ui| {
            ui.horizontal_wrapped(|ui| {
                themed_checkbox(ui, &mut self.tun.enabled, "启用内网穿透（总开关）");
                ui.add_space(6.0);
                if primary_btn(ui, "保存并应用").clicked() {
                    self.save_tunnel();
                }
                if tool_btn(ui, "刷新状态").clicked() {
                    crate::tunnel::poke(&self.st, "手动刷新穿透状态");
                }
            });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new("总开关打开后，下方的 IPv6 DDNS 与 frp 才会运行；两者可同时启用，App 自动线路固定 局域网 → DDNS → frp → 手动。")
                    .size(12.0)
                    .color(MUTED),
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if saved.enabled {
                    pill(ui, Some(RUNNING), "总开关已启用");
                } else {
                    pill(ui, None, "总开关未启用");
                }
                if saved.enabled && status.phase == "error" {
                    pill(ui, Some(CRASHED), "DDNS 需要处理");
                }
            });
            if let Some((ok, msg)) = &self.tun_msg {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(msg)
                        .size(11.0)
                        .color(if *ok { ACCENT_DEEP } else { CRASHED }),
                );
            }
            if saved.enabled != self.tun.enabled {
                ui.add_space(6.0);
                warn_note(ui, "有未应用的修改，点「保存并应用」后生效。");
            }
            // 不启用时不展示访问地址（还没生效）。
            if saved.enabled {
                let urls = crate::tunnel::access_urls(cfg, &status.ipv6);
                if !urls.is_empty() {
                    ui.add_space(8.0);
                    for (label, url) in urls {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(label).size(11.0).color(MUTED));
                            // 公网 URL 可能很长：展示做中间省略，复制/打开仍用完整地址，
                            // 避免整行把卡片撑得比窗口还宽（进而把下面的卡片挤到重叠）。
                            let shown = shorten_pill_text(&url, 58);
                            ui.label(
                                egui::RichText::new(&shown)
                                    .monospace()
                                    .size(12.0)
                                    .color(ACCENT_DEEP),
                            );
                            if ghost_btn(ui, "复制", ACCENT).clicked() {
                                ui.output_mut(|o| o.copied_text = url.clone());
                            }
                            if ghost_btn(ui, "打开", ACCENT).clicked() {
                                crate::win::open_path(url.clone());
                            }
                        });
                    }
                }
            }
        });

        ui.add_space(14.0);
        // 下方两张通道卡片只显示各自的状态和入口，不再重复总开关；
        // 真正宽屏才并排，其余情况上下排，避免窄列把卡片内容撑宽后互相重叠。
        if overview_two_columns(ui.available_width()) {
            ui.columns(2, |cols| {
                self.tunnel_overview_ddns_card(&mut cols[0], cfg, status);
                self.tunnel_overview_frp_card(&mut cols[1], cfg, status);
            });
        } else {
            self.tunnel_overview_ddns_card(ui, cfg, status);
            ui.add_space(14.0);
            self.tunnel_overview_frp_card(ui, cfg, status);
        }
    }

    /// 穿透总览下方 · IPv6 DDNS 通道卡片（只读状态 + 管理入口）。
    fn tunnel_overview_ddns_card(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &config::Config,
        status: &crate::tunnel::TunnelStatus,
    ) {
        let saved = &cfg.tunnel;
        let ddns_cfg = &saved.direct.ddns;
        let domain = crate::ddns::full_domain(ddns_cfg);
        // pill 内部是不换行的 horizontal；长域名先中间省略，避免把整张卡片撑出列宽。
        let domain_pill = shorten_pill_text(&domain, 34);
        section_card(ui, Icon::Signal, "IPv6 DDNS（公网直连）", |ui| {
            ui.horizontal_wrapped(|ui| {
                if !ddns_cfg.enabled {
                    pill(ui, None, "DDNS 未启用");
                } else if !saved.enabled {
                    pill(ui, Some(WARN), "等待总开关");
                } else if status.ddns_active {
                    let (dot, label) = match status.phase.as_str() {
                        "ok" => (RUNNING, "DDNS 正常"),
                        "error" => (CRASHED, "DDNS 异常"),
                        "warn" => (WARN, "DDNS 需要处理"),
                        "updating" => (WARN, "正在更新"),
                        "detecting" => (WARN, "正在检测"),
                        _ => (FAINT, "DDNS 待命"),
                    };
                    pill(ui, Some(dot), label);
                } else {
                    pill(ui, Some(MUTED), "DDNS 未运行");
                }
                if !domain_pill.is_empty() {
                    pill(ui, None, &domain_pill);
                }
            });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new("把域名指向本机最新 IPv6（AAAA），不需要端口转发；地址变化自动更新。")
                    .size(12.0)
                    .color(MUTED),
            );
            if !status.ipv6.is_empty() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(format!("本机 IPv6：{}", status.ipv6))
                            .size(11.0)
                            .color(FAINT),
                    )
                    .wrap(),
                );
            }
            if ddns_cfg.enabled && status.ddns_active {
                if !status.message.is_empty() {
                    ui.add(
                        egui::Label::new(egui::RichText::new(&status.message).size(11.0).color(MUTED))
                            .wrap(),
                    );
                }
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    if status.ddns_last_ok_ms > 0 && !status.ddns_last_ip.is_empty() {
                        pill(ui, None, &format!("上次成功 {}", status.ddns_last_ip));
                        pill(ui, None, &format!("{}前", fmt_ago(status.ddns_last_ok_ms)));
                    }
                    let force_text = if status.ddns_last_ok_ms <= 0 {
                        "等待首次更新".to_string()
                    } else if status.next_force_secs == 0 {
                        "本轮强制刷新".to_string()
                    } else {
                        format!("剩余 {}", fmt_secs(status.next_force_secs))
                    };
                    pill(ui, None, &format!("强制刷新：{}", force_text));
                    pill(ui, None, &format!("成功 {} / 失败 {}", status.ddns_updates, status.ddns_errors));
                });
            } else if ddns_cfg.enabled {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(ddns_off_reason(status)).size(11.0).color(FAINT),
                    )
                    .wrap(),
                );
            }
            if ddns_cfg.enabled && status.ipv6.is_empty() {
                ui.add_space(4.0);
                warn_note(ui, "没有可用的公网 IPv6 地址：DDNS 无法更新，请检查路由器/光猫的 IPv6 设置。");
            }
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if tool_btn(ui, "管理 IPv6 DDNS").clicked() {
                    self.tun_page = TunPage::Direct;
                }
                if tool_btn(ui, "去配置 Nginx 反代").clicked() {
                    self.tun_page = TunPage::Nginx;
                    self.ng_page = NgPage::Ddns;
                }
            });
        });
    }

    /// 穿透总览下方 · frp 通道卡片（只读状态 + 启停/管理入口 + 日志）。
    fn tunnel_overview_frp_card(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &config::Config,
        status: &crate::tunnel::TunnelStatus,
    ) {
        let saved = &cfg.tunnel;
        let active = saved.frp.tunnels.iter().filter(|t| t.enabled).count();
        let server = saved.frp.server_addr.trim();
        let server_pill = shorten_pill_text(server, 34);
        section_card(ui, Icon::Link, "frp 内网穿透", |ui| {
            ui.horizontal_wrapped(|ui| {
                let (dot, label) = match status.frp_state.as_str() {
                    "running" => (RUNNING, "frpc 运行中"),
                    "error" => (CRASHED, "frpc 异常"),
                    "starting" => (WARN, "正在启动"),
                    _ => (MUTED, "frpc 未运行"),
                };
                pill(ui, Some(dot), label);
                if let Some(pid) = status.frp_pid {
                    pill(ui, None, &format!("pid {pid}"));
                }
                if !server.is_empty() {
                    pill(ui, None, &server_pill);
                }
                pill(ui, None, &format!("连接 {active} 条"));
                if !saved.enabled {
                    pill(ui, Some(WARN), "等待总开关");
                }
            });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new("映射「本机文件服务」的连接会随远程入口下发给手机；其他连接映射自己的本地服务。")
                    .size(12.0)
                    .color(MUTED),
            );
            if !status.frp_message.is_empty() {
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&status.frp_message)
                            .size(11.0)
                            .color(if status.frp_state == "error" { CRASHED } else { MUTED }),
                    )
                    .wrap(),
                );
            }
            if !status.frp_log.trim().is_empty() {
                ui.add_space(4.0);
                foldable(ui, "frpc 日志（最近 12 行）", "frp_log", false, |ui| {
                    egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                        ui.label(
                            egui::RichText::new(status.frp_log.clone())
                                .monospace()
                                .size(10.5)
                                .color(MUTED),
                        );
                    });
                });
            }
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if status.frp_state == "running" && danger_btn(ui, "停止 frpc").clicked() {
                    crate::tunnel::stop_frp(&self.st);
                    self.tun_msg = Some((true, "frpc 已停止".into()));
                }
                if tool_btn(ui, "管理 frp 连接").clicked() {
                    self.tun_page = TunPage::Frp;
                }
            });
        });
    }

    // ---------------------------------------------------------------- 本机服务端口放行

    /// 解析「开放端口」文本框：逗号/空格分隔，1..=65535。
    fn parse_open_ports(text: &str) -> Result<Vec<u16>, String> {
        let mut ports = Vec::new();
        for tok in text.split(|c: char| c == ',' || c == '，' || c == ';' || c == ' ' || c == '\n') {
            let t = tok.trim();
            if t.is_empty() {
                continue;
            }
            match t.parse::<u16>() {
                Ok(p) if p > 0 => {
                    if p == crate::discovery::BEACON_PORT {
                        return Err(format!("{p} 是 UDP 发现端口，不需要写在这里"));
                    }
                    ports.push(p);
                }
                _ => return Err(format!("端口格式不对：{t}")),
            }
        }
        ports.sort_unstable();
        ports.dedup();
        Ok(ports)
    }

    /// 一次完成「保存配置 + 按需应用/恢复防火墙」。
    fn save_all_now(&mut self, cfg: &config::Config) -> bool {
        let ports = match Self::parse_open_ports(&self.svc_allow_text) {
            Ok(p) => p,
            Err(e) => {
                self.svc_msg = Some((false, e));
                return false;
            }
        };
        let old_takeover = cfg.local_services.takeover;
        let new_takeover = self.svc.takeover;
        let mut c = cfg.clone();
        c.local_services.takeover = new_takeover;
        c.local_services.allow_ports = ports;
        // 浏览器拦截开关在「服务 → 文件服务」页即时保存，这里不要用旧副本覆盖。
        c.local_services.block_browser = cfg.local_services.block_browser;
        match c.save() {
            Ok(_) => {
                self.st.set_cfg(c);
                self.st.log("防火墙/开放端口配置已保存");
                if old_takeover && !new_takeover {
                    crate::firewall::remove_now(&self.st);
                    self.svc_msg = Some((true, "已保存；恢复结果见下方状态。".into()));
                } else if !new_takeover {
                    self.svc_msg = Some((true, "已保存；未接管防火墙".into()));
                } else if crate::firewall::needs_apply(&self.st) {
                    crate::firewall::apply_now(&self.st);
                    self.svc_msg = Some((true, "已保存；应用结果见下方状态。".into()));
                } else {
                    self.svc_msg = Some((true, "已保存；防火墙规则已是最新".into()));
                }
                true
            }
            Err(e) => {
                self.svc_msg = Some((false, format!("保存失败：{e}")));
                false
            }
        }
    }

fn tunnel_direct(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &config::Config,
        status: &crate::tunnel::TunnelStatus,
    ) {
        let (_, want_help) = section_card_help(ui, Icon::Signal, "公网直连（IPv6 DDNS）", |ui| {
            self.tunnel_ipv6(ui, cfg, status);
        });
        if want_help {
            self.guide = Some(GuideKind::Ipv6);
        }
    }

    fn tunnel_ipv6(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &config::Config,
        status: &crate::tunnel::TunnelStatus,
    ) {
        let mut d = self.tun.direct.clone();
        let mut save_now = false;
        let mut detect_now = false;
        let mut force_now = false;
        let list: Vec<crate::ipv6::Candidate> = if self.tun_ipv6.is_empty() {
            status.candidates.clone()
        } else {
            self.tun_ipv6.clone()
        };
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new("域名指向本机最新 IPv6（AAAA），不需要端口转发；地址变化会自动更新。")
                .size(12.0)
                .color(MUTED),
        );
        ui.add_space(6.0);

        // 当前地址
        egui::Frame::none()
            .fill(ROW)
            .rounding(egui::Rounding::same(10.0))
            .inner_margin(egui::Margin::symmetric(12.0, 9.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("当前 IPv6").size(11.0).color(MUTED));
                    if status.ipv6.is_empty() {
                        ui.label(egui::RichText::new("尚未检测").size(12.0).color(FAINT));
                    } else {
                        ui.label(
                            egui::RichText::new(&status.ipv6)
                                .monospace()
                                .size(12.0)
                                .color(ACCENT_DEEP),
                        );
                        if ghost_btn(ui, "复制", ACCENT).clicked() {
                            ui.output_mut(|o| o.copied_text = status.ipv6.clone());
                        }
                    }
                    if tool_btn(ui, "检测本机 IPv6").clicked() {
                        detect_now = true;
                    }
                });
                if !list.is_empty() {
                    ui.add_space(2.0);
                    foldable(ui, "候选地址（✓ 为当前选用）", "ddns_candidates", false, |ui| {
                        egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                            for c in list.iter().take(30) {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        egui::RichText::new(if c.selected { "✓" } else { "·" })
                                            .size(12.0)
                                            .color(if c.selected { ACCENT } else { FAINT }),
                                    );
                                    ui.label(
                                        egui::RichText::new(&c.address)
                                            .monospace()
                                            .size(11.0)
                                            .color(if c.selected { ACCENT_DEEP } else { INFO }),
                                    );
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{} · {}h · {}",
                                            c.if_name,
                                            c.preferred_secs / 3600,
                                            c.reason
                                        ))
                                        .size(10.0)
                                        .color(FAINT),
                                    );
                                });
                            }
                        });
                    });
                }
            });

        if status.ipv6.is_empty() {
            ui.add_space(6.0);
            warn_note(
                ui,
                "没有可用的公网 IPv6 地址：DDNS 无法更新。请检查路由器/光猫的 IPv6 设置。",
            );
        }

        ui.add_space(8.0);
        themed_checkbox(ui, &mut d.ddns.enabled, "启用动态域名（DDNS）");

        // 不勾选时以下配置都不会生效，直接不显示。
        if d.ddns.enabled {
            ui.add_space(6.0);
            let provider_id = d.ddns.provider.clone();
            let meta = crate::ddns::provider(&provider_id).cloned();
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("服务商").color(MUTED));
                egui::ComboBox::from_id_salt("ddns_provider")
                    .selected_text(meta.as_ref().map(|m| m.name).unwrap_or("请选择"))
                    .show_ui(ui, |ui| {
                        for p in crate::ddns::PROVIDERS {
                            ui.selectable_value(&mut d.ddns.provider, p.id.to_string(), p.name);
                        }
                    });
                if let Some(m) = &meta {
                    if ghost_btn(ui, "打开注册页", ACCENT).clicked() {
                        crate::win::open_path(m.register);
                    }
                    if m.https_only {
                        pill(ui, Some(RUNNING), "仅 HTTPS");
                    }
                }
            });
            if let Some(m) = &meta {
                ui.label(
                    egui::RichText::new(format!("{}：{}", m.name, m.note))
                        .size(11.0)
                        .color(FAINT),
                );
            }
            ui.label(
                egui::RichText::new("修改域名会触发证书重签，已配对设备需要重新配对。")
                    .size(10.5)
                    .color(FAINT),
            );

            egui::Grid::new("ddns_fields")
                .num_columns(2)
                .spacing([14.0, 10.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("域名").color(MUTED));
                    text_input(
                        ui,
                        &mut d.ddns.domain,
                        320.0,
                        meta.as_ref().map(|m| m.domain_hint).unwrap_or(""),
                    );
                    ui.end_row();

                    ui.label(egui::RichText::new("Token / 密码").color(MUTED));
                    password_input(
                        ui,
                        &mut d.ddns.token,
                        320.0,
                        meta.as_ref().map(|m| m.token_hint).unwrap_or(""),
                    );
                    ui.end_row();

                    if meta.as_ref().map(|m| m.need_username).unwrap_or(false) {
                        ui.label(egui::RichText::new("用户名 / 邮箱").color(MUTED));
                        text_input(ui, &mut d.ddns.username, 320.0, "");
                        ui.end_row();
                    }

                    if d.ddns.provider == "cloudflare" {
                        ui.label(egui::RichText::new("Zone ID（可选）").color(MUTED));
                        text_input(ui, &mut d.ddns.zone_id, 320.0, "留空自动查找");
                        ui.end_row();
                        ui.label(egui::RichText::new("记录名（可选）").color(MUTED));
                        text_input(ui, &mut d.ddns.record_name, 320.0, "留空 = 上面的域名");
                        ui.end_row();
                    }

                    ui.label(egui::RichText::new("强制更新").color(MUTED));
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::DragValue::new(&mut d.ddns.interval_secs)
                                .range(30..=86400)
                                .speed(1.0),
                        );
                        ui.label(egui::RichText::new("秒一次").size(11.0).color(FAINT));
                        ui.add_space(6.0);
                        ui.add(egui::DragValue::new(&mut d.ddns.poll_ms).range(500..=10000).speed(1.0));
                        ui.label(egui::RichText::new("毫秒轮询地址").size(11.0).color(FAINT));
                    });
                    ui.end_row();

                    ui.label(egui::RichText::new("传输").color(MUTED));
                    ui.horizontal(|ui| {
                        themed_checkbox(ui, &mut d.ddns.use_https, "用 HTTPS 更新（推荐）");
                        if d.ddns.provider == "cloudflare" {
                            ui.label(egui::RichText::new("Cloudflare 必须 HTTPS").size(10.0).color(FAINT));
                        }
                    });
                    ui.end_row();
                });
        }

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            if primary_btn(ui, "保存并应用").clicked() {
                save_now = true;
            }
            if d.ddns.enabled {
                let saved = self.st.cfg();
                let ddns_ready = saved.tunnel.direct.ddns.enabled
                    && !saved.tunnel.direct.ddns.domain.is_empty()
                    && !saved.tunnel.direct.ddns.token.is_empty();
                ui.add_enabled_ui(ddns_ready && status.ddns_active, |ui| {
                    if tool_btn(ui, "立即更新 DNS").clicked() {
                        force_now = true;
                    }
                });
                if !ddns_ready {
                    ui.label(egui::RichText::new("先保存域名和 Token").size(10.5).color(FAINT));
                } else if !status.ddns_active {
                    ui.label(
                        egui::RichText::new("需到「穿透 → 总览」启用并保存")
                            .size(10.5)
                            .color(FAINT),
                    );
                }
            }
        });

        if d.ddns.enabled {
            ui.add_space(6.0);
            if status.ddns_active {
                ui.horizontal_wrapped(|ui| {
                    pill(
                        ui,
                        Some(match status.phase.as_str() {
                            "ok" => RUNNING,
                            "error" => CRASHED,
                            "warn" => WARN,
                            "updating" | "detecting" => WARN,
                            _ => FAINT,
                        }),
                        match status.phase.as_str() {
                            "ok" => "DDNS 正常",
                            "error" => "DDNS 异常",
                            "warn" => "DDNS 需要处理",
                            "updating" => "正在更新",
                            "detecting" => "正在检测",
                            _ => "待命",
                        },
                    );
                    if !status.ddns_last_ip.is_empty() {
                        pill(ui, None, &format!("上次成功 {}", status.ddns_last_ip));
                    }
                    if status.ddns_last_ok_ms > 0 {
                        pill(ui, None, &format!("{}前", fmt_ago(status.ddns_last_ok_ms)));
                    }
                    let force_text = if status.ddns_last_ok_ms <= 0 {
                        "等待首次更新".to_string()
                    } else if status.next_force_secs == 0 {
                        "本轮强制刷新".to_string()
                    } else {
                        format!("剩余 {}", fmt_secs(status.next_force_secs))
                    };
                    pill(ui, None, &force_text);
                    pill(ui, None, &format!("成功 {} / 失败 {}", status.ddns_updates, status.ddns_errors));
                });
                if !status.message.is_empty() {
                    ui.label(egui::RichText::new(&status.message).size(11.0).color(MUTED));
                }
            } else {
                ui.horizontal_wrapped(|ui| {
                    pill(ui, Some(FAINT), "DDNS 未运行");
                    ui.label(
                        egui::RichText::new(ddns_off_reason(status))
                            .size(11.0)
                            .color(FAINT),
                    );
                });
                if status.ddns_last_ok_ms > 0 && !status.ddns_last_ip.is_empty() {
                    ui.label(
                        egui::RichText::new(format!(
                            "上次成功：{} · {}前",
                            status.ddns_last_ip,
                            fmt_ago(status.ddns_last_ok_ms)
                        ))
                        .size(10.5)
                        .color(FAINT),
                    );
                }
            }
        }

        self.tun.direct = d;
        if save_now {
            self.save_tunnel();
        }
        if detect_now {
            match crate::tunnel::detect_ipv6_now(&self.st) {
                Ok(c) => {
                    self.tun_ipv6 = c;
                    self.tun_msg = Some((true, "已重新检测 IPv6".into()));
                }
                Err(e) => self.tun_msg = Some((false, e)),
            }
        }
        if force_now {
            crate::tunnel::force_update(&self.st);
            self.tun_msg = Some((true, "已请求立即更新 DDNS".into()));
        }
        let _ = cfg;
    }

    fn tunnel_frp(
        &mut self,
        ui: &mut egui::Ui,
        cfg: &config::Config,
        _status: &crate::tunnel::TunnelStatus,
    ) {
        self.frp_panel(ui, cfg);
    }

    fn frp_panel(&mut self, ui: &mut egui::Ui, cfg: &config::Config) {
        let port = self.st.cfg().port;
        let mut f = self.tun.frp.clone();
        let mut save_now = false;
        let mut refresh_now = false;
        let mut add_tunnel = false;
        let mut remove_idx: Option<usize> = None;

        // 「frp 连接」放在 frp 子页最上面：常用连接优先，服务端设置收到下面。
        ui.add_space(14.0);
        let (_, want_help) = section_card_help(ui, Icon::Link, "frp 连接（本机端口 → 公网入口）", |ui| {
            ui.label(
                egui::RichText::new("每条连接映射一个本地服务；文件服务连接固定跟随主端口。点「连接参数」展开编辑。")
                    .size(11.0)
                    .color(MUTED),
            );
            for i in 0..f.tunnels.len() {
                let mut t = f.tunnels[i].clone();
                let label = t.service_label(cfg.port);
                let file_service = t.is_file_service(cfg.port);
                let public = crate::tunnel::frp_public_url(&f, &t, cfg.port);
                ui.add_space(8.0);
                flat_card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        themed_checkbox(ui, &mut t.enabled, "启用");
                        ui.label(egui::RichText::new(&label).size(13.5).strong().color(INFO));
                        if !t.name.trim().is_empty() {
                            ui.label(egui::RichText::new(&t.name).size(10.5).color(FAINT));
                        }
                        pill(ui, None, frp_type_text(&t.proxy_type));
                        if let Some(url) = &public {
                            ui.label(egui::RichText::new("公网").size(10.5).color(FAINT));
                            ui.label(
                                egui::RichText::new(url)
                                    .monospace()
                                    .size(11.0)
                                    .color(ACCENT_DEEP),
                            );
                            if ghost_btn(ui, "复制", ACCENT).clicked() {
                                ui.output_mut(|o| o.copied_text = url.clone());
                            }
                        }
                        if !file_service {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if danger_btn(ui, "删除").clicked() {
                                    remove_idx = Some(i);
                                }
                            });
                        }
                    });
                    let tun_key = if t.id.is_empty() { format!("idx{i}") } else { t.id.clone() };
                    foldable(ui, "连接参数", &format!("frp_tun_{tun_key}"), file_service, |ui| {
                        egui::Grid::new(format!("frp_tun_grid_{i}"))
                            .num_columns(2)
                            .spacing([12.0, 8.0])
                            .show(ui, |ui| {
                                ui.label(egui::RichText::new("frps 代理名").color(MUTED));
                                text_input(ui, &mut t.name, 220.0, "httpcore");
                                ui.end_row();

                                if !file_service {
                                    ui.label(egui::RichText::new("展示名称").color(MUTED));
                                    text_input(ui, &mut t.service_name, 220.0, "例如 我的世界");
                                    ui.end_row();

                                    ui.label(egui::RichText::new("连接类型").color(MUTED));
                                    egui::ComboBox::from_id_salt(format!("frp_type_{i}"))
                                        .selected_text(frp_type_text(&t.proxy_type))
                                        .show_ui(ui, |ui| {
                                            for ty in ["tcp", "udp", "http", "https", "stcp", "xtcp"] {
                                                ui.selectable_value(
                                                    &mut t.proxy_type,
                                                    ty.to_string(),
                                                    frp_type_text(ty),
                                                );
                                            }
                                        });
                                    ui.end_row();

                                    ui.label(egui::RichText::new("本地地址").color(MUTED));
                                    text_input(ui, &mut t.local_host, 220.0, "127.0.0.1");
                                    ui.end_row();

                                    ui.label(egui::RichText::new("本地端口").color(MUTED));
                                    ui.add(
                                        egui::DragValue::new(&mut t.local_port)
                                            .range(1..=65535)
                                            .speed(1.0),
                                    );
                                    ui.end_row();
                                } else {
                                    ui.label(egui::RichText::new("本地端口").color(MUTED));
                                    ui.label(format!("跟随文件服务主端口 {port}"));
                                    ui.end_row();
                                }

                                let ty = t.proxy_type.trim().to_ascii_lowercase();
                                if matches!(ty.as_str(), "tcp" | "udp") {
                                    ui.label(egui::RichText::new("远程端口").color(MUTED));
                                    ui.add(
                                        egui::DragValue::new(&mut t.remote_port)
                                            .range(0..=65535)
                                            .speed(1.0),
                                    );
                                    ui.end_row();
                                    if ty == "tcp" && !file_service {
                                        ui.label(egui::RichText::new("HTTPS 展示").color(MUTED));
                                        themed_checkbox(ui, &mut t.https, "按 https:// 展示公网地址");
                                        ui.end_row();
                                    }
                                }
                                if matches!(ty.as_str(), "http" | "https") {
                                    ui.label(egui::RichText::new("内置域名").color(MUTED));
                                    text_input(ui, &mut t.builtin_domain, 260.0, "服务商分配，可留空");
                                    ui.end_row();
                                    ui.label(egui::RichText::new("自定义域名").color(MUTED));
                                    text_input(ui, &mut t.custom_domain, 260.0, "多个用英文逗号分隔");
                                    ui.end_row();
                                    ui.label(egui::RichText::new("子域名前缀").color(MUTED));
                                    text_input(ui, &mut t.subdomain, 260.0, "例如 home");
                                    ui.end_row();
                                    ui.label(egui::RichText::new("子域后缀").color(MUTED));
                                    text_input(ui, &mut t.subdomain_host, 260.0, "留空用 frps 地址");
                                    ui.end_row();
                                    if ty == "http" {
                                        ui.label(egui::RichText::new("URL 路由").color(MUTED));
                                        text_input(ui, &mut t.locations, 260.0, "例如 /, /pic");
                                        ui.end_row();
                                        ui.label(egui::RichText::new("Host 重写").color(MUTED));
                                        text_input(ui, &mut t.host_header_rewrite, 260.0, "可留空");
                                        ui.end_row();
                                    }
                                }
                                if matches!(ty.as_str(), "stcp" | "xtcp") {
                                    ui.label(egui::RichText::new("访问密码").color(MUTED));
                                    password_input(ui, &mut t.secret_key, 240.0, "visitor 需填相同值");
                                    ui.end_row();
                                    ui.label(egui::RichText::new("允许的 visitor").color(MUTED));
                                    text_input(ui, &mut t.allow_users, 240.0, "逗号分隔，留空 = 同 user 可访问");
                                    ui.end_row();
                                }
                                ui.label(egui::RichText::new("来源标记").color(MUTED));
                                text_input(ui, &mut t.source_tag, 240.0, "可留空");
                                ui.end_row();

                                ui.label(egui::RichText::new("代理选项").color(MUTED));
                                ui.horizontal_wrapped(|ui| {
                                    themed_checkbox(ui, &mut t.use_encryption, "加密");
                                    themed_checkbox(ui, &mut t.use_compression, "压缩");
                                });
                                ui.end_row();
                            });
                    });
                });
                f.tunnels[i] = t;
            }
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if tool_btn(ui, "＋ 添加连接").clicked() {
                    add_tunnel = true;
                }
            });
        });
        if want_help {
            self.guide = Some(GuideKind::Frp);
        }

        ui.add_space(14.0);
        section_card(ui, Icon::Cloud, "frp 服务端设置", |ui| {
            egui::Grid::new("frp_server")
                .num_columns(2)
                .spacing([14.0, 10.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("frps 地址").color(MUTED));
                    text_input(ui, &mut f.server_addr, 280.0, "frp.example.com（不要带 https://）");
                    ui.end_row();

                    ui.label(egui::RichText::new("控制端口").color(MUTED));
                    ui.add(egui::DragValue::new(&mut f.server_port).range(1..=65535).speed(1.0));
                    ui.end_row();

                    ui.label(egui::RichText::new("Token").color(MUTED));
                    password_input(ui, &mut f.token, 240.0, "可留空");
                    ui.end_row();

                    ui.label(egui::RichText::new("用户标识 user").color(MUTED));
                    text_input(ui, &mut f.user, 240.0, "部分服务商需要，可留空");
                    ui.end_row();

                    ui.label(egui::RichText::new("控制协议").color(MUTED));
                    egui::ComboBox::from_id_salt("frp_protocol")
                        .selected_text(f.protocol.clone())
                        .show_ui(ui, |ui| {
                            for p in ["tcp", "kcp", "quic", "websocket", "wss"] {
                                ui.selectable_value(&mut f.protocol, p.to_string(), p);
                            }
                        });
                    ui.end_row();

                    ui.label(egui::RichText::new("frpc.exe 路径").color(MUTED));
                    text_input(ui, &mut f.frpc_path, 280.0, "留空自动查找");
                    ui.end_row();

                    ui.label(egui::RichText::new("追加参数").color(MUTED));
                    text_input(ui, &mut f.extra_args, 280.0, "原样拼在命令行末尾，可留空");
                    ui.end_row();

                    ui.label(egui::RichText::new("传输").color(MUTED));
                    themed_checkbox(ui, &mut f.tls_enable, "控制连接启用 TLS（推荐）");
                    ui.end_row();
                });
        });

        if let Err(e) = crate::tunnel::validate_frp(&f, port) {
            ui.add_space(8.0);
            warn_note(ui, &format!("frp 配置有误：{e}"));
        }
        let conflicts = crate::tunnel::frp_conflicts(&self.st.cfg());
        for c in conflicts.iter().take(3) {
            ui.add_space(6.0);
            warn_note(ui, c);
        }

        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            if primary_btn(ui, "保存并应用").clicked() {
                save_now = true;
            }
            if tool_btn(ui, "刷新状态").clicked() {
                refresh_now = true;
            }
            if let Some((ok, msg)) = &self.tun_msg {
                ui.label(
                    egui::RichText::new(msg)
                        .size(11.0)
                        .color(if *ok { ACCENT_DEEP } else { CRASHED }),
                );
            }
        });

        self.tun.frp = f;

        if add_tunnel {
            let name = next_frp_name(&self.tun.frp.tunnels);
            let mut t = config::FrpTunnel::default();
            t.name = name;
            t.local_port = 8080;
            t.remote_port = 6000;
            t.normalize();
            self.tun.frp.tunnels.push(t);
            self.tun_msg = Some((true, "已添加连接（还没保存）".into()));
        }
        if let Some(i) = remove_idx {
            if i < self.tun.frp.tunnels.len() && !self.tun.frp.tunnels[i].is_file_service(cfg.port) {
                self.tun.frp.tunnels.remove(i);
                self.tun_msg = Some((true, "已删除连接（还没保存）".into()));
            }
        }
        if refresh_now {
            crate::tunnel::poke(&self.st, "手动刷新 frp 状态");
        }
        if save_now {
            self.save_tunnel();
        }
    }

/// 保存证书页草稿：只写用户可改的字段，运行态（已签发时间/到期/错误、导入文件名）
/// 一律以内存里的实时值为准，避免页面上的旧副本把后台刚签发的证书状态覆盖回去。
fn save_cert_draft(
    st: &crate::state::AppState,
    draft: &config::CertCfg,
) -> Result<(), String> {
    let mut c = st.cfg();
    let live = c.cert.clone();
    let mut next = draft.clone();
    next.imported_ms = live.imported_ms;
    next.cert_file = live.cert_file;
    next.key_file = live.key_file;
    next.acme_last_ms = live.acme_last_ms;
    next.acme_expire_ms = live.acme_expire_ms;
    next.acme_last_err = live.acme_last_err;
    c.cert = next;
    c.save().map_err(|e| format!("{e:#}"))?;
    st.set_cfg(c);
    Ok(())
}

fn tunnel_cert(&mut self, ui: &mut egui::Ui) {
        let mut cert = self.st.cfg().cert;
        let fp = self.st.tls_fingerprint();
        let prog = crate::acme::progress();
        let cfg_now = self.st.cfg();
        let ddns = cfg_now.tunnel.direct.ddns.clone();
        let domain = crate::acme::target_domain(&cfg_now);
        let auto_dns = crate::acme::auto_dns_provider(&ddns);
        let cert_state = crate::certs::state();
        let tunnels = cfg_now.tunnel.frp.tunnels.clone();
        let mut spawn_issue = false;
        // 证书页里所有小改动都立即落盘：以前只改临时变量，下一帧又从配置读回，
        // 表现就是「手动 TXT / 80 端口点了没反应、域名也打不进去」。
        let mut cert_dirty = false;
        // 本帧的证书动作：在 section_card 的闭包里只记录，闭包结束后再执行，
        // 避免一边渲染一边改配置/重签证书。
        let mut do_refresh = false;
        let mut do_regen_all = false;
        let mut act_regen: Option<String> = None;
        let mut act_self_signed: Option<String> = None;
        let mut act_import: Option<(String, String, String)> = None;
        let mut act_import_text: Option<(String, String, String)> = None;
        let mut frp_default_mode: Option<String> = None;

        section_card(ui, Icon::Lock, "DDNS 证书（主证书 / 公网域名入口）", |ui| {
            ui.horizontal_wrapped(|ui| {
                let label = match cert.mode.as_str() {
                    "acme" => "自动 Let's Encrypt",
                    "import" => "导入证书",
                    _ => "自签证书（默认）",
                };
                pill(
                    ui,
                    Some(if cert.mode == "self_signed" { FAINT } else { RUNNING }),
                    label,
                );
                if cert.mode == "acme" {
                    if cert.acme_expire_ms > 0 {
                        pill(
                            ui,
                            Some(RUNNING),
                            &format!("到期 {}", crate::acme::fmt_date(cert.acme_expire_ms)),
                        );
                    } else {
                        pill(ui, Some(WARN), "等首次签发");
                    }
                }
                if prog.running {
                    pill(ui, Some(WARN), "正在申请");
                }
                if cert_state.ddns.ok {
                    pill(
                        ui,
                        Some(RUNNING),
                        &format!(
                            "实际在用：{}",
                            match cert_state.ddns.actual.as_str() {
                                "acme" => "Let's Encrypt",
                                "import" => "导入证书",
                                _ => "自签",
                            }
                        ),
                    );
                }
            });
            if !fp.is_empty() {
                ui.label(
                    egui::RichText::new(format!("主证书指纹 {fp}"))
                        .monospace()
                        .size(10.0)
                        .color(FAINT),
                );
            }
            if !cert_state.ddns.names.is_empty() {
                ui.label(
                    egui::RichText::new(format!(
                        "按当前配置签给：{}",
                        cert_state.ddns.names.join("、")
                    ))
                    .size(10.0)
                    .color(FAINT),
                );
            }
            if !cert_state.ddns.note.is_empty() {
                ui.label(
                    egui::RichText::new(&cert_state.ddns.note)
                        .size(10.5)
                        .color(MUTED),
                );
            }
            ui.label(
                egui::RichText::new("主证书用于局域网、DDNS 域名和 Nginx 反代；手机配对时固定它的指纹。")
                    .size(12.0)
                    .color(MUTED),
            );

            ui.add_space(8.0);
            ui.label(egui::RichText::new("证书来源").size(11.0).color(FAINT));
            ui.horizontal_wrapped(|ui| {
                if choice_card(ui, "自签证书（默认）", cert.mode == "self_signed")
                    && cert.mode != "self_signed"
                {
                    cert.mode = "self_signed".into();
                    let _ = Self::save_cert_draft(&self.st, &cert);
                    match crate::tls::use_self_signed() {
                        Ok(f) => {
                            self.st.set_tls_fingerprint(f);
                            self.st.log("已切回自签证书（所有设备需要重新配对）");
                            self.cert_msg =
                                Some((true, "已切回自签证书；请用手机重新配对".into()));
                        }
                        Err(e) => {
                            self.cert_msg = Some((false, format!("切回自签证书失败: {e}")))
                        }
                    }
                }
                if choice_card(ui, "导入证书链 + 私钥", cert.mode == "import")
                    && cert.mode != "import"
                {
                    cert.mode = "import".into();
                    let _ = Self::save_cert_draft(&self.st, &cert);
                }
                if choice_card(ui, "自动 Let's Encrypt（可选）", cert.mode == "acme")
                    && cert.mode != "acme"
                {
                    cert.mode = "acme".into();
                    let _ = Self::save_cert_draft(&self.st, &cert);
                    match crate::tls::use_acme() {
                        Ok(f) => {
                            self.st.set_tls_fingerprint(f);
                            self.st.log("已切到自动证书（读取已签发的 ACME 证书）");
                            self.cert_msg =
                                Some((true, "已切到自动证书（指纹已更新，旧设备需重新配对）".into()));
                        }
                        Err(_) => self.cert_msg = Some((
                            true,
                            "已切到自动证书：还没签发，点「立即申请」即可".into(),
                        )),
                    }
                }
            });

            // -------------------------------------------------- 自动证书
            if cert.mode == "acme" {
                ui.add_space(10.0);
                egui::Grid::new("cert_acme_fields")
                    .num_columns(2)
                    .spacing([14.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(egui::RichText::new("域名").color(MUTED));
                        ui.horizontal(|ui| {
                            if text_input(ui, &mut cert.acme_domain, 280.0, "留空 = 用 DDNS 域名")
                                .changed()
                            {
                                cert_dirty = true;
                            }
                            if !domain.is_empty()
                                && ghost_btn(ui, &format!("用 {domain}"), ACCENT).clicked()
                            {
                                cert.acme_domain = domain.clone();
                                cert_dirty = true;
                            }
                        });
                        ui.end_row();

                        ui.label(egui::RichText::new("邮箱（可选）").color(MUTED));
                        if text_input(ui, &mut cert.acme_email, 300.0, "填了能收到到期提醒")
                            .changed()
                        {
                            cert_dirty = true;
                        }
                        ui.end_row();

                        ui.label(egui::RichText::new("验证方式").color(MUTED));
                        ui.horizontal_wrapped(|ui| {
                            if choice_card(ui, "自动 DNS", cert.acme_challenge == "dns") {
                                if cert.acme_challenge != "dns" {
                                    cert.acme_challenge = "dns".into();
                                    cert_dirty = true;
                                }
                            }
                            if choice_card(ui, "手动 TXT", cert.acme_challenge == "dns_manual") {
                                if cert.acme_challenge != "dns_manual" {
                                    cert.acme_challenge = "dns_manual".into();
                                    cert_dirty = true;
                                }
                            }
                            if choice_card(ui, "80 端口", cert.acme_challenge == "http") {
                                if cert.acme_challenge != "http" {
                                    cert.acme_challenge = "http".into();
                                    cert_dirty = true;
                                }
                            }
                        });
                        ui.end_row();

                        ui.label(egui::RichText::new("选项").color(MUTED));
                        ui.horizontal_wrapped(|ui| {
                            if themed_checkbox(ui, &mut cert.acme_auto, "到期自动续期") {
                                cert_dirty = true;
                            }
                            if themed_checkbox(
                                ui,
                                &mut cert.acme_staging,
                                "测试环境（不占额度，浏览器不认）",
                            ) {
                                cert_dirty = true;
                            }
                        });
                        ui.end_row();
                    });

                if cert.acme_challenge == "dns" && !auto_dns {
                    ui.add_space(6.0);
                    warn_note(
                        ui,
                        "当前 DDNS 服务商不支持自动写 TXT（仅 Cloudflare / DuckDNS）：需要手动添加，或改用「手动 TXT / 80 端口」。",
                    );
                }
                if cert.acme_challenge == "http" {
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(
                            "80 端口验证要求公网能访问本机 80 端口；运营商封 80 时请改用 DNS。",
                        )
                        .size(11.0)
                        .color(FAINT),
                    );
                }
                if cert.acme_challenge == "dns_manual" {
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(
                            "点「立即申请」→ 按界面给出的记录名和值添加 DNS TXT → 回来点「我已添加，继续验证」。\
                             手动模式不会自动续期，到期前需回来再点一次「立即申请」。",
                        )
                        .size(11.0)
                        .color(FAINT),
                    );
                    if ghost_btn(ui, "打开 dynv6 控制台", ACCENT).clicked() {
                        crate::win::open_path("https://dynv6.com/zones");
                    }
                }
                if domain.is_empty() {
                    ui.add_space(6.0);
                    warn_note(ui, "还没配置域名：先在「穿透 → IPv6 DDNS」填好域名和 Token。");
                }

                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.add_enabled_ui(!prog.running, |ui| {
                        if primary_btn(
                            ui,
                            if cert.acme_expire_ms > 0 { "保存并续期" } else { "立即申请" },
                        )
                        .clicked()
                        {
                            match Self::save_cert_draft(&self.st, &cert) {
                                Ok(()) => spawn_issue = true,
                                Err(e) => {
                                    self.cert_msg =
                                        Some((false, format!("保存证书设置失败: {e:#}")))
                                }
                            }
                        }
                        if tool_btn(ui, "保存设置").clicked() {
                            match Self::save_cert_draft(&self.st, &cert) {
                                Ok(()) => {
                                    self.cert_msg = Some((true, "证书设置已保存".into()))
                                }
                                Err(e) => {
                                    self.cert_msg =
                                        Some((false, format!("保存证书设置失败: {e:#}")))
                                }
                            }
                        }
                    });
                    if prog.running {
                        if tool_btn(ui, "取消申请").clicked() {
                            crate::acme::cancel();
                        }
                    }
                    if ghost_btn(ui, "打开证书目录", ACCENT).clicked() {
                        crate::win::open_path(
                            crate::config::data_dir().join("tls").display().to_string(),
                        );
                    }
                    if ghost_btn(ui, "证书文档", ACCENT).clicked() {
                        let doc = crate::config::app_dir().join("docs").join("CERT.md");
                        if doc.is_file() {
                            crate::win::open_path(doc.display().to_string());
                        } else {
                            self.st.log("没找到 docs/CERT.md：发行包里在 exe 同级的 docs 目录");
                            self.cert_msg =
                                Some((true, "证书文档在 exe 同级的 docs/CERT.md（源码仓库同路径）".into()));
                        }
                    }
                    if ghost_btn(ui, "去配置 DDNS", ACCENT).clicked() {
                        self.tun_page = TunPage::Direct;
                    }
                });

                ui.add_space(6.0);
                if prog.running {
                    ui.horizontal_wrapped(|ui| {
                        pill(ui, Some(WARN), "进行中");
                        ui.label(egui::RichText::new(&prog.stage).size(11.5).color(MUTED));
                    });
                    if let Some(m) = &prog.manual {
                        egui::Frame::none()
                            .fill(ROW)
                            .rounding(egui::Rounding::same(10.0))
                            .inner_margin(egui::Margin::symmetric(12.0, 9.0))
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new("要添加的 DNS TXT 记录")
                                        .size(11.0)
                                        .color(MUTED),
                                );
                                ui.label(egui::RichText::new(&m.hint).size(11.0).color(FAINT));
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new("面板 Name/Host（相对名）")
                                            .size(11.0)
                                            .color(MUTED),
                                    );
                                    ui.label(
                                        egui::RichText::new(&m.relative)
                                            .monospace()
                                            .size(11.5)
                                            .color(ACCENT_DEEP),
                                    );
                                    if ghost_btn(ui, "复制", ACCENT).clicked() {
                                        ui.output_mut(|o| o.copied_text = m.relative.clone());
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new("完整名（自检查询用）")
                                            .size(11.0)
                                            .color(MUTED),
                                    );
                                    ui.label(
                                        egui::RichText::new(&m.host)
                                            .monospace()
                                            .size(11.5)
                                            .color(FAINT),
                                    );
                                    if ghost_btn(ui, "复制", ACCENT).clicked() {
                                        ui.output_mut(|o| o.copied_text = m.host.clone());
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new("记录值").size(11.0).color(MUTED),
                                    );
                                    ui.label(
                                        egui::RichText::new(&m.value)
                                            .monospace()
                                            .size(11.5)
                                            .color(ACCENT_DEEP),
                                    );
                                    if ghost_btn(ui, "复制", ACCENT).clicked() {
                                        ui.output_mut(|o| o.copied_text = m.value.clone());
                                    }
                                });
                                ui.add_space(4.0);
                                if primary_btn(ui, "我已添加，继续验证").clicked() {
                                    crate::acme::confirm_manual();
                                }
                            });
                    }
                }
                if let Some((ok, msg)) = &prog.last {
                    ui.label(
                        egui::RichText::new(msg)
                            .size(11.5)
                            .color(if *ok { ACCENT_DEEP } else { CRASHED }),
                    );
                } else if !cert.acme_last_err.is_empty() && !prog.running {
                    ui.label(
                        egui::RichText::new(format!("上次失败：{}", cert.acme_last_err))
                            .size(11.5)
                            .color(CRASHED),
                    );
                }
                if cert.acme_expire_ms > 0 && !prog.running {
                    let left = cert.acme_expire_ms - crate::tunnel::now_ms();
                    if left > 0 && left < crate::acme::RENEW_AHEAD_MS {
                        ui.label(
                            egui::RichText::new(format!(
                                "证书还有 {} 到期：会自动续期，也可以现在点「保存并续期」",
                                fmt_secs((left / 1000).max(0) as u64)
                            ))
                            .size(11.0)
                            .color(WARN_DEEP),
                        );
                    }
                }
            }

            // -------------------------------------------------- 手动导入
            if cert.mode == "import" {
                ui.add_space(6.0);
                egui::Grid::new("cert_import")
                    .num_columns(2)
                    .spacing([14.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(egui::RichText::new("证书链 PEM").color(MUTED));
                        ui.horizontal(|ui| {
                            text_input(ui, &mut self.cert_cert, 320.0, "fullchain.pem / cert.pem");
                            if tool_btn(ui, "选择…").clicked() {
                                if let Some(p) = rfd::FileDialog::new()
                                    .add_filter("PEM", &["pem", "crt", "cer"])
                                    .pick_file()
                                {
                                    self.cert_cert = p.to_string_lossy().to_string();
                                }
                            }
                        });
                        ui.end_row();

                        ui.label(egui::RichText::new("私钥 PEM").color(MUTED));
                        ui.horizontal(|ui| {
                            text_input(ui, &mut self.cert_key, 320.0, "privkey.pem / key.pem");
                            if tool_btn(ui, "选择…").clicked() {
                                if let Some(p) = rfd::FileDialog::new()
                                    .add_filter("Key", &["pem", "key"])
                                    .pick_file()
                                {
                                    self.cert_key = p.to_string_lossy().to_string();
                                }
                            }
                        });
                        ui.end_row();
                    });
                ui.horizontal(|ui| {
                    if primary_btn(ui, "导入并热加载").clicked() {
                        let cert_pem = std::fs::read(self.cert_cert.trim());
                        let key_pem = std::fs::read(self.cert_key.trim());
                        match (cert_pem, key_pem) {
                            (Ok(c), Ok(k)) => {
                                match crate::tls::import_certificate(
                                    &c,
                                    &k,
                                    "custom-cert.pem",
                                    "custom-key.pem",
                                ) {
                                    Ok(new_fp) => {
                                        let mut cfg = self.st.cfg();
                                        cfg.cert.mode = "import".into();
                                        cfg.cert.cert_file = "custom-cert.pem".into();
                                        cfg.cert.key_file = "custom-key.pem".into();
                                        cfg.cert.imported_ms = crate::tunnel::now_ms();
                                        let _ = cfg.save();
                                        self.st.set_cfg(cfg);
                                        self.st.set_tls_fingerprint(new_fp.clone());
                                        self.st.log(format!(
                                            "已导入并热加载证书，新指纹 {new_fp}（已配对设备需重新配对）"
                                        ));
                                        self.cert_msg = Some((
                                            true,
                                            "导入成功，已热加载。请用手机重新配对（旧指纹已失效）"
                                                .into(),
                                        ));
                                    }
                                    Err(e) => {
                                        self.cert_msg = Some((false, format!("导入失败: {e:#}")))
                                    }
                                }
                            }
                            _ => {
                                self.cert_msg =
                                    Some((false, "证书/私钥文件读取失败，检查路径".into()))
                            }
                        }
                    }
                    if tool_btn(ui, "打开证书目录").clicked() {
                        crate::win::open_path(
                            crate::config::data_dir().join("tls").display().to_string(),
                        );
                    }
                });
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(
                        "也可以切到「自动 Let's Encrypt」自动签发，或用 acme.sh / certbot 签发后导入 fullchain 与 privkey。",
                    )
                    .size(11.0)
                    .color(MUTED),
                );
                ui.horizontal(|ui| {
                    if ghost_btn(ui, "acme.sh 文档", ACCENT).clicked() {
                        crate::win::open_path("https://github.com/acmesh-official/acme.sh");
                    }
                    if ghost_btn(ui, "certbot 文档", ACCENT).clicked() {
                        crate::win::open_path("https://certbot.eff.org/");
                    }
                });
            }

            if cert_dirty {
                // 域名/邮箱/验证方式/开关：改一个字就落盘，下一帧读回来的才是用户刚选的值。
                if let Err(e) = Self::save_cert_draft(&self.st, &cert) {
                    self.cert_msg = Some((false, format!("保存证书设置失败: {e:#}")));
                }
            }

            if let Some((ok, msg)) = &self.cert_msg {
                ui.label(
                    egui::RichText::new(msg)
                        .size(11.0)
                        .color(if *ok { ACCENT_DEEP } else { CRASHED }),
                );
            }

            // ------------------------------------------------ 证书刷新 / 重签
            ui.add_space(8.0);
            foldable(ui, "维护与重签（换指纹后需重新配对）", "cert_maintenance", false, |ui| {
                ui.label(
                    egui::RichText::new("改域名会自动重签并热加载；「重新生成」会换新指纹，已配对设备需要重新配对。")
                        .size(10.5)
                        .color(FAINT),
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if tool_btn(ui, "刷新证书").clicked() {
                        do_refresh = true;
                    }
                    if tool_btn(ui, "按当前域名/IP 重新生成自签").clicked() {
                        do_regen_all = true;
                    }
                    if ghost_btn(ui, "打开证书目录", ACCENT).clicked() {
                        crate::win::open_path(
                            crate::config::data_dir().join("tls").display().to_string(),
                        );
                    }
                });
            });
        });

        // ================================================================ frp 证书
        // 和 DDNS 主证书**完全分开**：每条 frp 连接一张，按它自己的域名（SNI）匹配。
        section_card(ui, Icon::Lock, "frp 连接证书（每条连接一张）", |ui| {
            ui.horizontal_wrapped(|ui| {
                pill(ui, Some(RUNNING), "默认：自签证书");
                pill(ui, None, "不支持 Let's Encrypt");
                pill(ui, None, &format!("{} 条连接", tunnels.len()));
                if cert_state.frp.iter().any(|c| c.mode == "import") {
                    pill(ui, Some(WARN), "有连接在用导入证书");
                }
            });
            ui.label(
                egui::RichText::new("每条连接可单独选自签或导入；按连接域名（SNI）匹配，裸 IP 入口仍用上面的主证书。")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add_space(4.0);
            if tool_btn(ui, "全部改回自签").clicked() {
                frp_default_mode = Some("self_signed".into());
            }

            for t in &tunnels {
                let mine = cert_state.frp.iter().find(|c| c.id == t.id);
                let label = t.service_label(cfg_now.port);
                let tunnel_name = if t.name.trim().is_empty() {
                    "httpcore"
                } else {
                    t.name.trim()
                };
                ui.add_space(8.0);
                flat_card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        pill(ui, Some(if t.enabled { RUNNING } else { FAINT }), &label);
                        ui.label(
                            egui::RichText::new(tunnel_name)
                                .size(12.5)
                                .strong()
                                .color(INFO),
                        );
                        ui.label(
                            egui::RichText::new(frp_type_text(&t.proxy_type))
                                .size(10.5)
                                .color(FAINT),
                        );
                        match mine {
                            Some(c) if c.ok => {
                                pill(
                                    ui,
                                    Some(if c.mode == "import" { WARN } else { RUNNING }),
                                    if c.mode == "import" { "导入证书" } else { "自签证书" },
                                );
                                if !c.fingerprint.is_empty() {
                                    let short: String =
                                        c.fingerprint.chars().take(16).collect();
                                    ui.label(
                                        egui::RichText::new(format!("{short}…"))
                                            .monospace()
                                            .size(10.5)
                                            .color(FAINT),
                                    );
                                }
                            }
                            Some(c) => {
                                pill(ui, Some(CRASHED), "证书异常");
                                ui.label(
                                    egui::RichText::new(&c.error).size(10.0).color(WARN_DEEP),
                                );
                            }
                            None => {
                                pill(ui, Some(FAINT), "等待生成");
                            }
                        }
                    });
                    let names = mine.map(|c| c.names.clone()).unwrap_or_default();
                    if names.is_empty() {
                        ui.label(
                            egui::RichText::new(
                                "没有自定义域名：只覆盖本机/节点地址；裸 IP 访问时使用主证书。",
                            )
                            .size(10.0)
                            .color(FAINT),
                        );
                    } else {
                        ui.label(
                            egui::RichText::new(format!("覆盖域名：{}", names.join("、")))
                                .size(10.0)
                                .color(FAINT),
                        );
                    }
                    ui.horizontal_wrapped(|ui| {
                        if tool_btn(ui, "重新生成").clicked() {
                            act_regen = Some(t.id.clone());
                        }
                        if tool_btn(ui, "导入证书…").clicked() {
                            self.frp_cert_target = t.id.clone();
                            self.frp_cert_msg = None;
                        }
                        if tool_btn(ui, "切回自签").clicked() {
                            act_self_signed = Some(t.id.clone());
                        }
                        if let Some(c) = mine {
                            if !c.dir.is_empty()
                                && ghost_btn(ui, "打开证书目录", ACCENT).clicked()
                            {
                                crate::win::open_path(c.dir.clone());
                            }
                        }
                    });
                });
            }

            // 导入表单：只对选中的那条连接显示
            if !self.frp_cert_target.is_empty() {
                let target_label = tunnels
                    .iter()
                    .find(|t| t.id == self.frp_cert_target)
                    .map(|t| t.service_label(cfg_now.port))
                    .unwrap_or_else(|| "那条连接".to_string());
                ui.add_space(8.0);
                egui::Frame::none()
                    .fill(MINT)
                    .stroke(egui::Stroke::new(1.0_f32, CARD_STROKE))
                    .rounding(egui::Rounding::same(12.0))
                    .inner_margin(egui::Margin::symmetric(14.0, 10.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            egui::RichText::new(format!("给「{target_label}」导入证书"))
                                .size(12.0)
                                .strong()
                                .color(INFO),
                        );
                        ui.label(
                            egui::RichText::new("选择配对的证书链和私钥文件，或直接粘贴 PEM 文本。")
                                .size(10.5)
                                .color(MUTED),
                        );
                        ui.add_space(4.0);
                        if themed_checkbox(
                            ui,
                            &mut self.frp_cert_paste,
                            "没有文件，直接粘贴 PEM 文本",
                        ) {
                            self.frp_cert_msg = None;
                        }
                        if self.frp_cert_paste {
                            ui.label(
                                egui::RichText::new("证书链 PEM")
                                    .size(10.5)
                                    .color(FAINT),
                            );
                            text_area(
                                ui,
                                &mut self.frp_cert_pem,
                                ui.available_width().min(560.0),
                                4,
                                "-----BEGIN CERTIFICATE-----",
                            );
                            ui.label(egui::RichText::new("私钥 PEM").size(10.5).color(FAINT));
                            text_area(
                                ui,
                                &mut self.frp_cert_key_pem,
                                ui.available_width().min(560.0),
                                4,
                                "-----BEGIN PRIVATE KEY-----",
                            );
                        } else {
                            ui.horizontal(|ui| {
                                text_input(
                                    ui,
                                    &mut self.frp_cert_cert,
                                    300.0,
                                    "证书链 PEM（fullchain.pem / cert.pem）",
                                );
                                if tool_btn(ui, "选择…").clicked() {
                                    if let Some(p) = rfd::FileDialog::new()
                                        .add_filter("PEM", &["pem", "crt", "cer"])
                                        .pick_file()
                                    {
                                        self.frp_cert_cert = p.to_string_lossy().to_string();
                                    }
                                }
                            });
                            ui.horizontal(|ui| {
                                text_input(
                                    ui,
                                    &mut self.frp_cert_key,
                                    300.0,
                                    "私钥 PEM（privkey.pem / key.pem）",
                                );
                                if tool_btn(ui, "选择…").clicked() {
                                    if let Some(p) = rfd::FileDialog::new()
                                        .add_filter("Key", &["pem", "key"])
                                        .pick_file()
                                    {
                                        self.frp_cert_key = p.to_string_lossy().to_string();
                                    }
                                }
                            });
                        }
                        ui.horizontal_wrapped(|ui| {
                            if primary_btn(ui, "导入并热加载").clicked() {
                                if self.frp_cert_paste {
                                    act_import_text = Some((
                                        self.frp_cert_target.clone(),
                                        self.frp_cert_pem.clone(),
                                        self.frp_cert_key_pem.clone(),
                                    ));
                                } else {
                                    act_import = Some((
                                        self.frp_cert_target.clone(),
                                        self.frp_cert_cert.trim().to_string(),
                                        self.frp_cert_key.trim().to_string(),
                                    ));
                                }
                            }
                            if ghost_btn(ui, "取消", MUTED).clicked() {
                                self.frp_cert_target.clear();
                                self.frp_cert_msg = None;
                            }
                            if let Some((ok, msg)) = &self.frp_cert_msg {
                                ui.label(
                                    egui::RichText::new(msg)
                                        .size(11.0)
                                        .color(if *ok { ACCENT_DEEP } else { CRASHED }),
                                );
                            }
                        });
                    });
            }

            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                if tool_btn(ui, "刷新证书").clicked() {
                    do_refresh = true;
                }
                if ghost_btn(ui, "打开 frp 证书目录", ACCENT).clicked() {
                    let dir = crate::certs::frp_cert_root();
                    let _ = std::fs::create_dir_all(&dir);
                    crate::win::open_path(dir.display().to_string());
                }
                if ghost_btn(ui, "去配置 frp 连接", ACCENT).clicked() {
                    self.tun_page = TunPage::Frp;
                }
            });
        });

        // ------------------------------------------------ 执行本帧动作
        if let Some(mode) = frp_default_mode {
            cert.frp.mode = mode.clone();
            if let Err(e) = Self::save_cert_draft(&self.st, &cert) {
                self.frp_cert_msg = Some((false, format!("保存 frp 证书默认值失败: {e:#}")));
            } else {
                if let Err(e) = crate::certs::apply_frp_default(&self.st, &mode) {
                    self.frp_cert_msg = Some((false, e));
                } else {
                    self.frp_cert_msg = Some((true, "frp 证书默认来源已保存".into()));
                }
            }
        }
        if do_refresh {
            match crate::certs::refresh(&self.st) {
                Ok(()) => {
                    self.cert_msg = Some((true, "证书已按当前配置刷新并热加载".into()));
                    self.frp_cert_msg = Some((true, "证书已刷新".into()));
                }
                Err(e) => {
                    self.cert_msg = Some((false, format!("刷新证书失败: {e}")));
                    self.frp_cert_msg = Some((false, format!("刷新证书失败: {e}")));
                }
            }
        }
        if do_regen_all {
            match crate::certs::regenerate(&self.st) {
                Ok(()) => {
                    self.cert_msg = Some((
                        true,
                        "已按当前域名/IP 重新生成自签证书；指纹已变，请用手机重新配对".into(),
                    ));
                }
                Err(e) => self.cert_msg = Some((false, format!("重新生成失败: {e}"))),
            }
        }
        if let Some(id) = act_regen {
            match crate::certs::regenerate_tunnel(&self.st, &id) {
                Ok(()) => {
                    self.frp_cert_msg = Some((true, "这条连接的证书已重新生成".into()))
                }
                Err(e) => self.frp_cert_msg = Some((false, e)),
            }
        }
        if let Some(id) = act_self_signed {
            match crate::certs::set_tunnel_self_signed(&self.st, &id) {
                Ok(()) => {
                    self.frp_cert_msg = Some((true, "已切回自签证书".into()))
                }
                Err(e) => self.frp_cert_msg = Some((false, e)),
            }
        }
        if let Some((id, cert_file, key_file)) = act_import {
            if cert_file.is_empty() || key_file.is_empty() {
                self.frp_cert_msg = Some((false, "证书和私钥文件都要选".into()));
            } else {
                match (
                    std::fs::read(&cert_file),
                    std::fs::read(&key_file),
                ) {
                    (Ok(c), Ok(k)) => {
                        match crate::certs::import_tunnel_cert(&self.st, &id, &c, &k) {
                            Ok(fp) => {
                                self.frp_cert_msg = Some((
                                    true,
                                    format!(
                                        "导入成功并已热加载（指纹 {}）",
                                        &fp[..16.min(fp.len())]
                                    ),
                                ));
                                self.frp_cert_target.clear();
                            }
                            Err(e) => self.frp_cert_msg = Some((false, e)),
                        }
                    }
                    _ => {
                        self.frp_cert_msg =
                            Some((false, "证书/私钥文件读取失败，检查路径".into()))
                    }
                }
            }
        }
        if let Some((id, cert_pem, key_pem)) = act_import_text {
            if !cert_pem.contains("BEGIN CERTIFICATE") {
                self.frp_cert_msg =
                    Some((false, "粘贴的内容里没有证书（要找 BEGIN CERTIFICATE）".into()));
            } else if !key_pem.contains("PRIVATE KEY") {
                self.frp_cert_msg = Some((
                    false,
                    "粘贴的内容里没有私钥（要找 BEGIN PRIVATE KEY / BEGIN EC PRIVATE KEY）".into(),
                ));
            } else {
                match crate::certs::import_tunnel_cert(
                    &self.st,
                    &id,
                    cert_pem.as_bytes(),
                    key_pem.as_bytes(),
                ) {
                    Ok(fp) => {
                        self.frp_cert_msg = Some((
                            true,
                            format!(
                                "导入成功并已热加载（指纹 {}）",
                                &fp[..16.min(fp.len())]
                            ),
                        ));
                        self.frp_cert_target.clear();
                        self.frp_cert_pem.clear();
                        self.frp_cert_key_pem.clear();
                    }
                    Err(e) => self.frp_cert_msg = Some((false, e)),
                }
            }
        }

        if spawn_issue {
            crate::acme::start(self.st.clone(), "申请");
        }
    }
fn security(&mut self, ui: &mut egui::Ui, cfg: &config::Config) {
        match self.sec_page {
            SecPage::Overview => self.sec_overview(ui, cfg),
            SecPage::Firewall => self.sec_firewall(ui, cfg),
            SecPage::Pairing => self.sec_pairing(ui),
            SecPage::Remote => self.sec_remote(ui),
            SecPage::Gate => self.sec_gate(ui),
            SecPage::Tls => self.sec_tls(ui),
        }
    }

    fn sec_overview(&mut self, ui: &mut egui::Ui, cfg: &config::Config) {
        let fw = self.st.firewall.status();
        section_card(ui, Icon::Shield, "安全概览", |ui| {
            ui.horizontal_wrapped(|ui| {
                let (dot, label) = match fw.state.as_str() {
                    "applied" => (
                        if fw.effective { RUNNING } else { WARN },
                        if fw.effective { "已接管并生效" } else { "已写入，待复核" },
                    ),
                    "unverified" => (WARN, "已写入但未生效"),
                    "pending" => (WARN, "待应用"),
                    "error" => (CRASHED, "接管失败"),
                    _ => (MUTED, "未接管"),
                };
                pill(ui, Some(dot), &format!("防火墙 {label}"));
                pill(
                    ui,
                    Some(if cfg.security.confirm_pair { RUNNING } else { WARN }),
                    if cfg.security.confirm_pair { "配对需确认" } else { "配对免确认" },
                );
                pill(
                    ui,
                    Some(if cfg.security.client_gate.require_signature { RUNNING } else { WARN }),
                    if cfg.security.client_gate.require_signature { "严格签名" } else { "仅令牌" },
                );
                pill(ui, Some(if cfg.security.remote_enabled { RUNNING } else { MUTED }),
                    if cfg.security.remote_enabled { "远程密钥开启" } else { "远程密钥关闭" },
                );
                pill(ui, Some(RUNNING), "敏感配置已加密");
            });
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new("令牌、密钥、配对码与密码均加密保存；证书和私钥用 Windows DPAPI 封存，换用户或换机器后需重新生成证书并重新配对。")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add_space(4.0);
            let fp = self.st.tls_fingerprint();
            ui.label(
                egui::RichText::new(if fp.is_empty() {
                    "证书指纹：尚未生成".to_string()
                } else {
                    format!("证书指纹 {fp}")
                })
                .size(10.0)
                .color(FAINT),
            );
        });
    }

    fn sec_firewall(&mut self, ui: &mut egui::Ui, cfg: &config::Config) {
        let fw = self.st.firewall.status();
        section_card(ui, Icon::Shield, "防火墙与开放端口", |ui| {
            ui.horizontal_wrapped(|ui| {
                if self.svc.takeover {
                    pill(ui, Some(RUNNING), "接管开启");
                } else {
                    pill(ui, None, "未接管");
                }
                if !fw.elevated {
                    pill(ui, None, "普通权限");
                }
                let (dot, label) = match fw.state.as_str() {
                    "applied" => (
                        if fw.effective { RUNNING } else { WARN },
                        if fw.effective { "已生效" } else { "待复核" },
                    ),
                    "unverified" => (WARN, "未生效"),
                    "pending" => (WARN, "待应用"),
                    "error" => (CRASHED, "接管失败"),
                    _ => (MUTED, "未接管"),
                };
                pill(ui, Some(dot), label);
            });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new("接管后只保留放行端口，其余入站 TCP 阻断；取消接管自动恢复原规则。")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add_space(8.0);
            themed_checkbox(ui, &mut self.svc.takeover, "接管 Windows 防火墙（只改入站）");

            // 未接管时开放端口/自检都不生效，不显示。
            if self.svc.takeover {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("额外开放端口").size(12.0).color(MUTED));
                    text_input(ui, &mut self.svc_allow_text, 240.0, "例如 80,443,8080");
                });
                ui.label(
                    egui::RichText::new("TCP 端口，逗号或空格分隔；主端口会自动放行。")
                        .size(10.0)
                        .color(FAINT),
                );
                let mut opened: Vec<u16> = vec![cfg.port];
                if crate::nginx::AVAILABLE && cfg.nginx.enabled && cfg.nginx.port > 0 {
                    opened.push(cfg.nginx.port);
                }
                for tok in
                    self.svc_allow_text.split(|c: char| c == ',' || c == '，' || c == ' ' || c == ';')
                {
                    if let Ok(p) = tok.trim().parse::<u16>() {
                        if p > 0 {
                            opened.push(p);
                        }
                    }
                }
                let exp = self.st.exposure.status();
                let mut missing: Vec<u16> = exp
                    .listening
                    .iter()
                    .filter(|p| !p.loopback_only)
                    .filter(|p| !opened.contains(&p.port))
                    .map(|p| p.port)
                    .collect();
                missing.sort_unstable();
                missing.dedup();
                if !missing.is_empty() {
                    ui.add_space(4.0);
                    warn_note(
                        ui,
                        &format!(
                            "这些端口正在监听，接管后会被拦截：{}。仍需访问就加进「额外开放端口」。",
                            missing
                                .iter()
                                .take(12)
                                .map(|p| format!("{p}"))
                                .collect::<Vec<_>>()
                                .join("、")
                        ),
                    );
                }
            }
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if primary_btn(ui, "保存并应用").clicked() {
                    let cfg = self.st.cfg();
                    self.save_all_now(&cfg);
                }
                if self.svc.takeover && tool_btn(ui, "自检").clicked() {
                    let st = self.st.clone();
                    std::thread::spawn(move || crate::firewall::verify(&st));
                }
                if ghost_btn(ui, "刷新状态", ACCENT).clicked() {
                    crate::firewall::refresh(&self.st);
                }
                if let Some((ok, msg)) = &self.svc_msg {
                    ui.label(
                        egui::RichText::new(msg)
                            .size(11.0)
                            .color(if *ok { ACCENT_DEEP } else { CRASHED }),
                    );
                }
            });
            if !fw.message.is_empty() {
                ui.add_space(6.0);
                ui.label(egui::RichText::new(&fw.message).size(11.0).color(MUTED));
            }
            if fw.desired {
                ui.label(
                    egui::RichText::new(format!(
                        "放行 TCP {} · 拦截范围 {} · 配置 {} · 出站 {}",
                        fw.allow_ports
                            .iter()
                            .map(|p| p.to_string())
                            .collect::<Vec<_>>()
                            .join(","),
                        fw.block_ranges,
                        fw.profiles,
                        if fw.outbound_allowed { "允许" } else { "被拦截" }
                    ))
                    .size(10.0)
                    .color(FAINT),
                );
            }
            if !fw.checks.is_empty() {
                ui.add_space(4.0);
                foldable(ui, "自检明细", "fw_checks", true, |ui| {
                    for c in fw.checks.iter() {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(if c.ok { "✔" } else { "✘" })
                                    .size(12.0)
                                    .color(if c.ok { RUNNING } else { CRASHED }),
                            );
                            ui.label(egui::RichText::new(&c.name).size(11.0).color(MUTED));
                            ui.label(egui::RichText::new(&c.detail).size(10.0).color(FAINT));
                        });
                    }
                });
            }
        });
    }

    fn sec_pairing(&mut self, ui: &mut egui::Ui) {
        section_card(ui, Icon::Phone, "配对策略", |ui| {
            let mut confirm = self.sec_confirm_pair;
            if themed_checkbox(ui, &mut confirm, "新设备配对需要电脑端确认") {
                self.sec_confirm_pair = confirm;
                let mut c = self.st.cfg();
                c.security.confirm_pair = confirm;
                let _ = c.save();
                self.st.set_cfg(c);
            }
            ui.label(
                egui::RichText::new("开启后，手机输对配对码仍需在本机点「允许」；删除过的设备重新配对也必须确认。")
                    .size(11.0)
                    .color(MUTED),
            );
        });
    }

    fn sec_remote(&mut self, ui: &mut egui::Ui) {
        section_card(ui, Icon::Key, "访问密钥", |ui| {
            let mut remote_on = self.st.cfg().security.remote_enabled;
            if themed_checkbox(ui, &mut remote_on, "允许异地设备用访问密钥直接配对") {
                let mut c = self.st.cfg();
                c.security.remote_enabled = remote_on;
                match c.save() {
                    Ok(_) => {
                        self.st.set_cfg(c);
                        self.st.log(if remote_on {
                            "已开启远程密钥配对"
                        } else {
                            "已关闭远程密钥配对"
                        });
                    }
                    Err(e) => self.st.log(format!("保存远程访问开关失败: {e}")),
                }
            }
            ui.label(
                egui::RichText::new("异地设备用它直接配对，不必再输 6 位动态码。")
                    .size(11.0)
                    .color(MUTED),
            );
            // 开关关闭时不会接受远程配对，密钥区不显示。
            if remote_on {
                ui.add_space(6.0);
                let cfg = self.st.cfg();
                let key = cfg.security.remote_key.clone();
                if key.is_empty() {
                    warn_note(ui, "还没有密钥，重启服务端会自动生成。");
                } else {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("密钥").size(11.0).color(MUTED));
                        ui.label(
                            egui::RichText::new(if self.show_remote_key {
                                group_secret(&key)
                            } else {
                                "•••••••• •••••••• •••••••• ••••••••".to_string()
                            })
                            .monospace()
                            .size(13.0)
                            .color(ACCENT_DEEP),
                        );
                        if ghost_btn(ui, if self.show_remote_key { "隐藏" } else { "显示" }, MUTED).clicked() {
                            self.show_remote_key = !self.show_remote_key;
                        }
                        if ghost_btn(ui, "复制", ACCENT).clicked() {
                            ui.output_mut(|o| o.copied_text = group_secret(&key));
                        }
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ghost_btn(ui, "重新生成密钥", ACCENT).clicked() {
                            let mut c = self.st.cfg();
                            c.security.remote_key = crate::config::gen_remote_key();
                            match c.save() {
                                Ok(_) => {
                                    self.st.set_cfg(c);
                                    self.show_remote_key = true;
                                    self.st.log("已重新生成远程访问密钥：旧密钥立即失效");
                                }
                                Err(e) => self.st.log(format!("保存远程访问密钥失败: {e}")),
                            }
                        }
                        ui.label(
                            egui::RichText::new("只发给可信的人；怀疑泄露就重新生成。")
                                .size(10.0)
                                .color(FAINT),
                        );
                    });
                }
            }
        });
    }

    fn sec_gate(&mut self, ui: &mut egui::Ui) {
        section_card(ui, Icon::Check, "客户端准入", |ui| {
            let mut strict = self.sec_require_sig;
            if themed_checkbox(ui, &mut strict, "严格客户端验证（每个请求都要设备签名）") {
                self.sec_require_sig = strict;
                let mut c = self.st.cfg();
                c.security.client_gate.require_signature = strict;
                match c.save() {
                    Ok(_) => {
                        self.st.set_cfg(c);
                        self.st.log(if strict {
                            "已开启严格客户端验证"
                        } else {
                            "已改为仅校验令牌"
                        });
                    }
                    Err(e) => self.st.log(format!("保存客户端准入设置失败: {e}")),
                }
            }
            ui.label(
                egui::RichText::new("开启后，已配对设备每个请求都要签名；浏览器和扫描器一律拒绝。")
                    .size(11.0)
                    .color(MUTED),
            );
            // 关闭时没有额外的准入要求，不显示时钟偏差等细节。
            if strict {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(format!(
                        "允许的时钟偏差：{} 秒",
                        self.st.cfg().security.client_gate.skew_secs
                    ))
                    .size(10.0)
                    .color(FAINT),
                );
            }
        });
    }

    fn sec_tls(&mut self, ui: &mut egui::Ui) {
        section_card(ui, Icon::Lock, "传输安全", |ui| {
            ui.label(
                egui::RichText::new("全程 HTTPS（TLS 1.2/1.3）+ 证书指纹固定；删除或拉黑设备会立刻断开连接。")
                    .size(11.0)
                    .color(MUTED),
            );
            let fp = self.st.tls_fingerprint();
            if !fp.is_empty() {
                ui.label(
                    egui::RichText::new(format!("当前证书指纹 {fp}"))
                        .size(10.0)
                        .color(FAINT),
                );
            }
        });
    }

    fn services_page(&mut self, ui: &mut egui::Ui, _ctx: &egui::Context, cfg: &config::Config) {
        match self.svc_page {
            SvcPage::Overview => self.svc_overview(ui, cfg),
            SvcPage::File => self.svc_file(ui, cfg),
            SvcPage::Remote => self.svc_remote(ui, cfg),
        }
    }

    fn svc_overview(&mut self, ui: &mut egui::Ui, cfg: &config::Config) {
        let up = self.st.up.load(std::sync::atomic::Ordering::Relaxed);
        let ng = crate::nginx::status(&self.st);
        let ts = self.st.tunnel().status();
        let ddns_on = cfg.tunnel.ddns_on();
        let domain = crate::ddns::full_domain(&cfg.tunnel.direct.ddns);
        let domain_pill = shorten_pill_text(&domain, 34);
        let rule_total = cfg.nginx.rules.len();
        let rule_on = cfg.nginx.rules.iter().filter(|r| r.enabled).count();
        let mut goto_nginx = false;
        let mut goto_ddns = false;
        let mut goto_frp = false;

        section_card(ui, Icon::Plug, "服务总览", |ui| {
            ui.horizontal_wrapped(|ui| {
                pill(ui, Some(if up { RUNNING } else { CRASHED }), if up { "文件服务运行中" } else { "文件服务未监听" });
                pill(ui, Some(if ddns_on { RUNNING } else { MUTED }), if ddns_on { "DDNS 已启用" } else { "DDNS 未启用" });
                pill(ui, Some(if ng.running { RUNNING } else { MUTED }), if ng.running { "Nginx 运行中" } else { "Nginx 未运行" });
                pill(ui, Some(if ts.frp_state == "running" { RUNNING } else if ts.frp_state == "error" { CRASHED } else { MUTED }), if ts.frp_state == "running" { "frp 运行中" } else { "frp 未运行" });
            });
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(format!(
                    "文件服务端口 {} · 防火墙放行 TCP {}",
                    active_listen_port(&self.st, cfg),
                    crate::exposure::allowed_ports(cfg)
                        .iter()
                        .map(|p| p.to_string())
                        .collect::<Vec<_>>()
                        .join(",")
                ))
                .size(12.0)
                .color(MUTED),
            );
        });

        ui.add_space(14.0);
        section_card(ui, Icon::Cloud, "Nginx 反代（DDNS 代理配置）", |ui| {
            ui.horizontal_wrapped(|ui| {
                pill(ui, Some(if ng.running { RUNNING } else if cfg.nginx.enabled { WARN } else { MUTED }),
                    if ng.running { "运行中" } else if cfg.nginx.enabled { "已启用 / 未运行" } else { "未启用" });
                pill(ui, None, &format!("端口 {}", cfg.nginx.port));
                pill(ui, None, &format!("规则 {rule_on}/{rule_total} 启用"));
            });
            ui.add_space(4.0);
            ui.label(egui::RichText::new("DDNS 域名 + 路径转给本机其他服务；只监听 HTTPS，复用文件服务证书。").size(12.0).color(MUTED));
            if !domain.is_empty() {
                ui.label(egui::RichText::new(format!("域名 {domain}")).size(11.0).color(ACCENT_DEEP));
            }
            if !ng.error.is_empty() {
                ui.label(egui::RichText::new(format!("错误：{}", ng.error)).size(11.0).color(CRASHED));
            }
            ui.add_space(6.0);
            if tool_btn(ui, "管理 Nginx 反代").clicked() {
                goto_nginx = true;
            }
        });

        ui.add_space(14.0);
        section_card(ui, Icon::Signal, "IPv6 DDNS", |ui| {
            ui.horizontal_wrapped(|ui| {
                pill(ui, Some(if ddns_on { RUNNING } else { MUTED }), if ddns_on { "运行中" } else { "未启用" });
                if !domain.is_empty() {
                    pill(ui, None, &format!("域名 {domain_pill}"));
                }
                if !ts.ipv6.is_empty() {
                    pill(ui, None, &format!("IPv6 {}", ts.ipv6));
                }
            });
            ui.add_space(4.0);
            ui.label(egui::RichText::new("把域名指向本机最新 IPv6，不需要端口转发。").size(12.0).color(MUTED));
            if !ts.message.is_empty() {
                ui.label(egui::RichText::new(&ts.message).size(11.0).color(FAINT));
            }
            ui.add_space(6.0);
            if tool_btn(ui, "去「穿透」页配置 IPv6 DDNS").clicked() {
                goto_ddns = true;
            }
        });

        ui.add_space(14.0);
        section_card(ui, Icon::Link, "frp 内网穿透", |ui| {
            ui.horizontal_wrapped(|ui| {
                pill(ui, Some(if ts.frp_state == "running" { RUNNING } else if ts.frp_state == "error" { CRASHED } else { MUTED }),
                    if ts.frp_state == "running" { "frpc 运行中" } else if ts.frp_state == "error" { "frpc 异常" } else { "frpc 未运行" });
                if !cfg.tunnel.frp.server_addr.trim().is_empty() {
                    pill(ui, None, &shorten_pill_text(cfg.tunnel.frp.server_addr.trim(), 34));
                }
                pill(ui, None, &format!("连接 {} 条", cfg.tunnel.frp.tunnels.iter().filter(|t| t.enabled).count()));
            });
            ui.add_space(4.0);
            ui.label(egui::RichText::new("frp 可用；映射「本机文件服务」的连接会作为远程入口下发给手机。").size(12.0).color(MUTED));
            if !ts.frp_message.is_empty() && ts.frp_state == "error" {
                ui.label(egui::RichText::new(&ts.frp_message).size(11.0).color(CRASHED));
            }
            ui.add_space(6.0);
            if tool_btn(ui, "去「穿透」页配置 frp").clicked() {
                goto_frp = true;
            }
        });

        if goto_nginx {
            self.tab = Tab::Tunnel;
            self.tun_page = TunPage::Nginx;
            self.ng_page = NgPage::Ddns;
        } else if goto_frp {
            self.tab = Tab::Tunnel;
            self.tun_page = TunPage::Frp;
        } else if goto_ddns {
            self.tab = Tab::Tunnel;
            self.tun_page = TunPage::Direct;
        }
    }

    fn svc_file(&mut self, ui: &mut egui::Ui, cfg: &config::Config) {
        let up = self.st.up.load(std::sync::atomic::Ordering::Relaxed);
        let listening = active_listen_port(&self.st, cfg);
        section_card(ui, Icon::Folder, "文件服务（HTTPcore 主端口）", |ui| {
            ui.horizontal_wrapped(|ui| {
                pill(ui, Some(if up { RUNNING } else { CRASHED }), if up { "HTTPS 监听中" } else { "未监听" });
                pill(ui, None, &format!("端口 {}", listening));
                pill(ui, None, "TLS 1.2/1.3");
                if cfg.security.client_gate.require_signature {
                    pill(ui, Some(ACCENT), "请求签名");
                }
            });
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(format!("https://{}:{}", config::lan_ip(), listening))
                    .size(13.0)
                    .color(ACCENT_DEEP),
            );
            if listening != cfg.port {
                ui.add_space(4.0);
                warn_note(
                    ui,
                    &format!("端口已改为 {}，重启程序后生效；当前仍监听 {}", cfg.port, listening),
                );
            }
            ui.label(
                egui::RichText::new("文件、消息、远程桌面共用这个 HTTPS 端口。")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add_space(10.0);
            let mut block = cfg.local_services.block_browser;
            if themed_checkbox(ui, &mut block, "禁止浏览器访问文件服务") {
                let mut c = cfg.clone();
                c.local_services.block_browser = block;
                match c.save() {
                    Ok(_) => {
                        self.st.set_cfg(c.clone());
                        self.svc.block_browser = block;
                        self.st.log(if block {
                            "文件服务已禁止浏览器入口"
                        } else {
                            "文件服务浏览器入口已放开"
                        });
                    }
                    Err(e) => self.st.log(format!("保存浏览器访问开关失败：{e}")),
                }
            }
            if !block {
                ui.add_space(4.0);
                warn_note(ui, "浏览器能打开根路径并看到服务存在；文件接口仍需令牌。");
            }
        });

        ui.add_space(14.0);
        collapsible_card(ui, Icon::Shield, "入站防火墙", "svc_file_fw", false, |ui| {
            let fw = self.st.firewall.status();
            let (dot, label) = if fw.desired && fw.effective {
                (RUNNING, "已接管并生效")
            } else if fw.desired {
                (WARN, "待应用 / 待复核")
            } else {
                (MUTED, "未接管")
            };
            pill(ui, Some(dot), label);
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(format!(
                    "放行文件服务端口 {} 和已启用的 Nginx 外部端口，其余入站 TCP 阻断。",
                    cfg.port
                ))
                .size(11.0)
                .color(MUTED),
            );
            if !crate::win::is_elevated() {
                ui.add_space(4.0);
                warn_note(ui, "当前不是管理员，入站规则不会写入。");
            }
        });
    }

    fn svc_remote(&mut self, ui: &mut egui::Ui, cfg: &config::Config) {
        section_card(ui, Icon::Monitor, "远程桌面（手机控制这台电脑）", |ui| {
            ui.horizontal_wrapped(|ui| {
                if cfg.remote.enabled {
                    pill(ui, Some(RUNNING), "总开关已开启");
                } else {
                    pill(ui, None, "总开关已关闭");
                }
                pill(ui, None, &format!("会话 {}/{}", self.remote_sessions.len(), cfg.remote.max_sessions));
                if cfg.remote.enabled {
                    if cfg.remote.input_enabled {
                        pill(ui, None, "可操作鼠标键盘");
                    } else {
                        pill(ui, Some(WARN), "仅查看");
                    }
                }
            });
            ui.add_space(8.0);
            let mut enabled = cfg.remote.enabled;
            if themed_checkbox(ui, &mut enabled, "允许远程访问（总开关）") {
                self.request_remote_change(RemoteAsk::Global(!cfg.remote.enabled));
            }
            ui.label(
                egui::RichText::new("开启后，还需在「设备 → 已配对」里为每台设备勾选「允许远程控制」。")
                    .size(11.0)
                    .color(MUTED),
            );
            if cfg.remote.enabled {
                ui.add_space(6.0);
                warn_note(ui, "远程会话会真实操作鼠标键盘；不需要时请关闭总开关。");
                ui.add_space(4.0);
                if tool_btn(ui, "管理设备的远程权限").clicked() {
                    self.tab = Tab::Devices;
                    self.dev_page = DevPage::Paired;
                }
            }
        });

        if !self.remote_sessions.is_empty() {
            ui.add_space(14.0);
            section_card(ui, Icon::Phone, "正在进行的远程会话", |ui| {
                for s in self.remote_sessions.clone() {
                    flat_card().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(&s.device).size(14.0).strong().color(INFO));
                            pill(ui, Some(WARN), "远程控制中");
                            ui.label(
                                egui::RichText::new(format!("来自 {}", if s.ip.is_empty() { "—" } else { &s.ip }))
                                    .size(11.0)
                                    .color(FAINT),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if danger_btn(ui, "断开").clicked() {
                                    self.st.remote.kick(s.id);
                                    self.st.log(format!("已手动断开 {} 的远程会话", s.device));
                                }
                            });
                        });
                        ui.label(
                            egui::RichText::new(format!(
                                "开始于 {} · {} 帧 / {} · 实测 {}fps（手机请求 {}）· {}kbps · {}x{}",
                                crate::state::fmt_local(s.started, true, false),
                                s.frames,
                                crate::state::fmt_bytes(s.bytes),
                                s.actual_fps,
                                s.fps,
                                s.bitrate,
                                s.width,
                                s.height
                            ))
                            .size(11.0)
                            .color(MUTED),
                        );
                    });
                    ui.add_space(6.0);
                }
                if self.remote_sessions.len() > 1 {
                    if danger_btn(ui, "全部断开").clicked() {
                        self.st.remote.kick_all();
                        self.st.log("已手动断开全部远程会话");
                    }
                }
            });
        }

        // 不勾选总开关时，下面的编码/并发/输入设置都不会生效，直接不显示。
        if cfg.remote.enabled {
            ui.add_space(14.0);
            section_card(ui, Icon::Gear, "远程桌面设置", |ui| {
                let refresh = crate::remote::display_refresh_hz();
                ui.horizontal_wrapped(|ui| {
                    pill(ui, None, &format!("显示器 {refresh} Hz"));
                    pill(ui, None, "画质由手机端配置");
                    pill(ui, None, "码率最高 40Mbps");
                });
                ui.add_space(6.0);
                let mut dirty = false;
                ui.label(egui::RichText::new("编码方式").size(11.0).color(MUTED));
                ui.horizontal_wrapped(|ui| {
                    for (id, label) in [
                        ("auto", "自动（硬件优先）"),
                        ("hardware", "H.264 硬件优先"),
                        ("software", "H.264 软件（多线程）"),
                        ("jpeg", "MJPEG 兼容"),
                    ] {
                        if choice_card(ui, label, self.remote_cfg.codec == id) {
                            self.remote_cfg.codec = id.to_string();
                            dirty = true;
                        }
                    }
                });
                ui.label(
                    egui::RichText::new("硬件编码失败会自动回退到软件编码；MJPEG 只在 H.264 不可用时兜底。")
                        .size(10.5)
                        .color(FAINT),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("并发会话").size(11.0).color(MUTED));
                    dirty |= ui
                        .add(egui::Slider::new(&mut self.remote_cfg.max_sessions, 1..=4))
                        .changed();
                });
                dirty |= themed_checkbox(
                    ui,
                    &mut self.remote_cfg.input_enabled,
                    "允许手机操作鼠标键盘（关闭 = 仅查看）",
                );
                if dirty {
                    self.remote_cfg_dirty = true;
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if primary_btn(ui, "保存设置").clicked() {
                        let mut c = cfg.clone();
                        c.remote = self.remote_cfg.clone();
                        c.remote.normalize();
                        self.remote_cfg = c.remote.clone();
                        match c.save() {
                            Ok(_) => {
                                self.st.set_cfg(c);
                                self.remote_cfg_dirty = false;
                                let msg = "远程桌面设置已保存（新会话生效）".to_string();
                                self.st.log(&msg);
                                self.remote_msg = Some((true, msg));
                            }
                            Err(e) => self.remote_msg = Some((false, format!("保存失败：{e}"))),
                        }
                    }
                    if self.remote_cfg_dirty {
                        ui.label(egui::RichText::new("有未保存的修改").size(11.0).color(WARN_DEEP));
                    }
                });
                if let Some((ok, msg)) = &self.remote_msg {
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(msg)
                            .size(11.0)
                            .color(if *ok { ACCENT_DEEP } else { CRASHED }),
                    );
                }
            });
        }
    }

    fn svc_nginx(&mut self, ui: &mut egui::Ui, cfg: &config::Config) {
        ui.horizontal_wrapped(|ui| {
            if choice_card(ui, "DDNS 代理配置", self.ng_page == NgPage::Ddns) {
                self.ng_page = NgPage::Ddns;
            }
            if choice_card(ui, "frp 配置（开发中）", self.ng_page == NgPage::Frp) {
                self.ng_page = NgPage::Frp;
            }
        });
        ui.add_space(10.0);
        match self.ng_page {
            NgPage::Ddns => self.svc_nginx_ddns(ui, cfg),
            NgPage::Frp => {
                section_card(ui, Icon::Link, "frp 的 Nginx 配置", |ui| {
                    ui.horizontal_wrapped(|ui| {
                        pill(ui, Some(WARN), "开发中");
                        ui.label(
                            egui::RichText::new("开发中，暂不支持")
                                .size(15.0)
                                .strong()
                                .color(WARN_DEEP),
                        );
                    });
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new("frp 的 Nginx 配置开发中，暂不支持；目前只提供 DDNS 的 Nginx 代理配置。")
                            .size(11.0)
                            .color(MUTED),
                    );
                });
            }
        }
    }

    fn svc_nginx_ddns(&mut self, ui: &mut egui::Ui, cfg: &config::Config) {
        let mut ng = self.nginx_cfg.clone();
        let st = crate::nginx::status(&self.st);
        // 后台 apply 线程完成后会把结果写进 nginx 状态；按状态 rev 结算「正在应用」提示，
        // 保证卡片顶部和规则区显示的是最终结果而不是永远停在半路。
        settle_nginx_apply_ui(
            &mut self.nginx_apply_pending,
            self.nginx_apply_base_rev,
            self.nginx_apply_base_ms,
            &st,
            &mut self.nginx_msg,
        );
        let cert = crate::certs::state();
        let domain = crate::nginx::current_domain(cfg);
        let mut save_now = false;
        let mut restart_now = false;
        let mut add_rule = false;
        let mut remove_rule: Option<usize> = None;

        let (_, want_help) = section_card_help(ui, Icon::Cloud, "DDNS 域名 Nginx 代理配置", |ui| {
            ui.horizontal_wrapped(|ui| {
                pill(
                    ui,
                    Some(if st.running { RUNNING } else if ng.enabled { WARN } else { MUTED }),
                    if st.running { "运行中" } else if ng.enabled { "已启用 / 未运行" } else { "未启用" },
                );
                if ng.enabled {
                    pill(ui, Some(ACCENT), "仅 HTTPS");
                    pill(ui, None, &format!("外部端口 {}", if ng.port == 0 { 443 } else { ng.port }));
                    if let Some(pid) = st.pid {
                        pill(ui, None, &format!("pid {pid}"));
                    }
                    if cert.ddns.ok {
                        pill(
                            ui,
                            None,
                            &format!(
                                "证书：{}",
                                match cert.ddns.actual.as_str() {
                                    "acme" => "Let's Encrypt",
                                    "import" => "导入证书",
                                    _ => "自签",
                                }
                            ),
                        );
                    }
                }
            });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new("用 DDNS 域名按路径把请求转给本机其他服务；只监听 HTTPS，复用文件服务证书。")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add_space(8.0);
            themed_checkbox(ui, &mut ng.enabled, "启用 DDNS 的 Nginx 转发");

            // 不勾选时，端口/路径/规则都不会生效，直接不显示，勾选后才展开。
            if ng.enabled {
                ui.add_space(8.0);
                section_title(ui, "基础设置");
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("外部 HTTPS 端口").color(MUTED));
                    ui.add(egui::DragValue::new(&mut ng.port).range(1..=65535).speed(1.0));
                    if tool_btn(ui, "恢复默认 443").clicked() {
                        ng.port = 443;
                    }
                    ui.label(
                        egui::RichText::new(format!("不能是文件服务端口 {}", cfg.port))
                            .size(10.5)
                            .color(FAINT),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("nginx.exe 路径").color(MUTED));
                    text_input(ui, &mut ng.nginx_path, 360.0, "留空自动查找");
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if domain.is_empty() {
                        pill(ui, Some(WARN), "DDNS 域名未配置");
                    } else {
                        pill(ui, Some(RUNNING), &format!("域名 {domain}"));
                    }
                    if !st.cert_fingerprint.is_empty() {
                        let fp = &st.cert_fingerprint;
                        ui.label(
                            egui::RichText::new(format!("证书指纹 {}", &fp[..fp.len().min(16)]))
                                .monospace()
                                .size(10.0)
                                .color(FAINT),
                        );
                    }
                });
                if domain.is_empty() {
                    ui.add_space(4.0);
                    warn_note(ui, "还没配置 DDNS 域名：可用 IP 访问，但浏览器会报证书域名不符。");
                }
                if cfg.nginx.enabled != ng.enabled
                    || cfg.nginx.port != ng.port
                    || cfg.nginx.nginx_path != ng.nginx_path
                {
                    ui.add_space(4.0);
                    warn_note(ui, "有未保存的修改，点「保存并应用」后生效。");
                }
                if !st.message.is_empty() {
                    ui.label(
                        egui::RichText::new(&st.message)
                            .size(11.0)
                            .color(if st.error.is_empty() { MUTED } else { CRASHED }),
                    );
                }
                if !st.error.is_empty() {
                    ui.label(
                        egui::RichText::new(format!("错误：{}", st.error))
                            .size(11.0)
                            .color(CRASHED),
                    );
                }
                if !st.config_path.is_empty() {
                    ui.label(
                        egui::RichText::new(format!("配置：{} · Nginx：{}", st.config_path, st.nginx_exe))
                            .size(10.0)
                            .color(FAINT),
                    );
                }
            }
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if primary_btn(ui, "保存并应用").clicked() {
                    save_now = true;
                }
                if ng.enabled && tool_btn(ui, "重新应用 / 重启 Nginx").clicked() {
                    restart_now = true;
                }
                if let Some((ok, msg)) = &self.nginx_msg {
                    ui.label(
                        egui::RichText::new(msg)
                            .size(11.0)
                            .color(if *ok { ACCENT_DEEP } else { CRASHED }),
                    );
                }
            });
        });
        if want_help {
            self.guide = Some(GuideKind::Nginx);
        }

        if ng.enabled {
            ui.add_space(14.0);
            collapsible_card(
                ui,
                Icon::Link,
                "路径转发规则（域名 + 路径 → 本机服务）",
                "svc_nginx_rules",
                true,
                |ui| {
                    ui.label(
                        egui::RichText::new("默认保留完整路径；勾「去掉前缀」后 /api/xxx 会转发成 /xxx。")
                            .size(11.0)
                            .color(MUTED),
                    );
                    if ng.rules.is_empty() {
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new("还没有规则，点下面「添加规则」，例如 /api → 127.0.0.1:8080。")
                                .size(11.0)
                                .color(FAINT),
                        );
                    }
                    let port = if ng.port == 0 { 443 } else { ng.port };
                    let url_host = if domain.is_empty() {
                        "<DDNS 域名>".to_string()
                    } else {
                        domain.clone()
                    };
                    let url_port = if port == 443 {
                        String::new()
                    } else {
                        format!(":{port}")
                    };
                    for i in 0..ng.rules.len() {
                        let (path_now, host_now, port_now) = {
                            let r = &ng.rules[i];
                            (r.path.clone(), r.target_host.clone(), r.target_port)
                        };
                        ui.add_space(8.0);
                        flat_card().show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let r = &mut ng.rules[i];
                            ui.horizontal_wrapped(|ui| {
                                themed_checkbox(ui, &mut r.enabled, "启用");
                                text_input(ui, &mut r.name, 160.0, "名称（例如 API）");
                                text_input(ui, &mut r.path, 140.0, "/api");
                                ui.label(egui::RichText::new("→").color(MUTED));
                                text_input(ui, &mut r.target_host, 150.0, "127.0.0.1");
                                ui.label(egui::RichText::new(":").color(MUTED));
                                ui.add(egui::DragValue::new(&mut r.target_port).range(1..=65535).speed(1.0));
                                themed_checkbox(ui, &mut r.strip_prefix, "去掉路径前缀");
                                if danger_btn(ui, "删除").clicked() {
                                    remove_rule = Some(i);
                                }
                            });
                            let target = format!(
                                "http://{}:{}",
                                if host_now.trim().is_empty() { "127.0.0.1" } else { host_now.trim() },
                                port_now
                            );
                            let p = if path_now.trim().is_empty() { "/" } else { path_now.trim() };
                            ui.label(
                                egui::RichText::new(format!(
                                    "https://{url_host}{url_port}{p}  →  {target}{}",
                                    if r.strip_prefix { "（去掉前缀）" } else { "" }
                                ))
                                .monospace()
                                .size(11.0)
                                .color(ACCENT_DEEP),
                            );
                            if r.target_port == cfg.port {
                                ui.label(
                                    egui::RichText::new("⚠ 不能指向文件服务端口，请改成其他服务的端口。")
                                        .size(10.5)
                                        .color(WARN_DEEP),
                                );
                            }
                        });
                    }
                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        if tool_btn(ui, "＋ 添加规则").clicked() {
                            add_rule = true;
                        }
                        if let Some((ok, msg)) = &self.nginx_msg {
                            ui.label(
                                egui::RichText::new(msg)
                                    .size(11.0)
                                    .color(if *ok { ACCENT_DEEP } else { CRASHED }),
                            );
                        }
                    });
                    ui.add_space(6.0);
                    mint_note(ui, "证书复用「穿透 → 证书」里的主证书，不单独维护。");
                },
            );
        }

        // 回写本地副本（保存时再规范化，避免编辑路径/主机时每帧被改写导致光标乱跳）
        self.nginx_cfg = ng.clone();

        if add_rule {
            let path = next_nginx_path(&self.nginx_cfg.rules);
            self.nginx_cfg.rules.push(config::NginxRule {
                enabled: true,
                name: String::new(),
                path,
                target_host: "127.0.0.1".into(),
                target_port: 8080,
                strip_prefix: false,
            });
            self.nginx_msg = Some((true, "已添加规则（还没保存）".into()));
        }
        if let Some(i) = remove_rule {
            if i < self.nginx_cfg.rules.len() {
                self.nginx_cfg.rules.remove(i);
                self.nginx_msg = Some((true, "已删除规则（还没保存）".into()));
            }
        }
        if save_now {
            let mut cand = self.st.cfg();
            cand.nginx = self.nginx_cfg.clone();
            for r in &mut cand.nginx.rules {
                r.normalize();
            }
            match crate::nginx::validate_config(&cand) {
                Err(e) => {
                    self.nginx_msg = Some((false, format!("配置有误：{e}")));
                    self.st.log(format!("Nginx 配置校验失败：{e}"));
                }
                Ok(()) => match cand.save() {
                    Ok(_) => {
                        let enabled = cand.nginx.enabled;
                        self.nginx_cfg = cand.nginx.clone();
                        self.st.set_cfg(cand);
                        self.nginx_msg = Some((true, "已保存，正在应用配置…".into()));
                        self.st.log(if enabled {
                            "Nginx 反代配置已保存，正在启动/重启"
                        } else {
                            "Nginx 反代已关闭，正在停止"
                        });
                        self.nginx_apply_pending = true;
                        self.nginx_apply_base_ms = crate::state::now_ms();
                        self.nginx_apply_base_rev = crate::nginx::status(&self.st).rev;
                        let st2 = self.st.clone();
                        std::thread::spawn(move || match crate::nginx::apply_now(&st2) {
                            Ok(m) => st2.log(format!("Nginx 转发：{m}")),
                            Err(e) => st2.log(format!("Nginx 转发应用失败：{e}")),
                        });
                    }
                    Err(e) => self.nginx_msg = Some((false, format!("保存失败：{e}"))),
                },
            }
        }
        if restart_now {
            let st2 = self.st.clone();
            self.nginx_msg = Some((true, "正在重新应用 Nginx 配置…".into()));
            self.nginx_apply_pending = true;
            self.nginx_apply_base_ms = crate::state::now_ms();
            self.nginx_apply_base_rev = crate::nginx::status(&self.st).rev;
            std::thread::spawn(move || match crate::nginx::restart_now(&st2) {
                Ok(m) => st2.log(format!("Nginx 转发：{m}")),
                Err(e) => st2.log(format!("Nginx 转发应用失败：{e}")),
            });
        }
    }

    fn settings(&mut self, ui: &mut egui::Ui) {
        // 顶部卡片页导航：点哪张卡片，下面就换成哪一页，没有二级跳转。
        match self.set_page {
            SetPage::Server => self.settings_server(ui),
            SetPage::Startup => self.settings_startup(ui),
            SetPage::UiLock => self.settings_ui_lock(ui),
            SetPage::Playback => self.settings_playback(ui),
            SetPage::Pairing => self.settings_pairing(ui),
            SetPage::Logs => self.settings_logs(ui),
            SetPage::About => self.settings_about(ui),
        }
    }

    fn settings_server(&mut self, ui: &mut egui::Ui) {
        section_card(ui, Icon::Monitor, "服务器", |ui| {
            egui::Grid::new("set_server")
                .num_columns(2)
                .spacing([18.0, 12.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("服务器名称").color(MUTED));
                    text_input(ui, &mut self.edit_name, 260.0, "");
                    ui.end_row();

                    ui.label(egui::RichText::new("端口").color(MUTED));
                    text_input(ui, &mut self.edit_port, 100.0, "");
                    ui.end_row();

                    ui.label(egui::RichText::new("共享目录").color(MUTED));
                    ui.horizontal(|ui| {
                        text_input(ui, &mut self.edit_root, 380.0, "");
                        if tool_btn(ui, "选择…").clicked() {
                            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                                self.edit_root = p.to_string_lossy().to_string();
                            }
                        }
                    });
                    ui.end_row();

                    ui.label(egui::RichText::new("文本编辑").color(MUTED));
                    themed_checkbox(ui, &mut self.edit_allow, "允许手机编辑共享文本");
                    ui.end_row();
                });
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                if primary_btn(ui, "保存").clicked() {
                    let new_name = self.edit_name.trim().to_string();
                    if new_name != self.st.cfg().server_name {
                        if let Err(e) = crate::state::set_server_name(&self.st, &new_name) {
                            self.st.log(format!("服务器名称未保存：{e}"));
                            self.server_msg = Some((false, format!("保存失败：{e}")));
                            return;
                        }
                    }
                    let new_port = match self.edit_port.trim().parse::<u16>() {
                        Ok(p) if p > 0 => p,
                        _ => {
                            self.server_msg = Some((false, "保存失败：端口必须是 1–65535".into()));
                            return;
                        }
                    };
                    let mut c = self.st.cfg();
                    c.share_root = self.edit_root.trim().to_string();
                    c.allow_edit = self.edit_allow;
                    c.port = new_port;
                    if let Err(e) = std::fs::create_dir_all(&c.share_root) {
                        self.server_msg = Some((false, format!("共享目录创建失败：{e}")));
                        return;
                    }
                    match c.save() {
                        Ok(_) => {
                            let restart_note = if new_port != self.st.cfg().port {
                                "；端口改动需重启程序生效"
                            } else {
                                ""
                            };
                            self.st.set_cfg(c);
                            self.server_msg = Some((
                                true,
                                format!("已保存（名称立即生效{restart_note}）"),
                            ));
                            self.st.log(format!("服务器设置已保存{restart_note}"));
                        }
                        Err(e) => self.server_msg = Some((false, format!("保存失败：{e}"))),
                    }
                }
                if tool_btn(ui, "打开共享目录").clicked() {
                    self.open_path_debounced(self.edit_root.clone());
                }
                ui.label(
                    egui::RichText::new("名称立即生效；端口需重启程序生效")
                        .size(10.0)
                        .color(FAINT),
                );
            });
            if let Some((ok, msg)) = &self.server_msg {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(msg)
                        .size(11.0)
                        .color(if *ok { ACCENT_DEEP } else { CRASHED }),
                );
            }
        });
    }

    fn settings_startup(&mut self, ui: &mut egui::Ui) {
        section_card(ui, Icon::Rocket, "启动与通知", |ui| {
            let mut auto = self.st.cfg().autostart;
            if themed_checkbox(ui, &mut auto, "登录 Windows 后自动运行") {
                let mut c = self.st.cfg();
                c.autostart = auto;
                let _ = c.save();
                let hidden = c.autostart_hidden;
                self.st.set_cfg(c);
                let st = self.st.clone();
                std::thread::spawn(move || {
                    let ok = crate::win::set_autostart(auto, hidden);
                    st.log(if ok { "已更新开机自启" } else { "开机自启设置失败（可能被安全软件拦截）" });
                });
            }
            // 没有开启自启时，自启方式不生效，不显示。
            if auto {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("自启方式").size(11.0).color(MUTED));
                    let mut hidden = self.st.cfg().autostart_hidden;
                    let mut changed = false;
                    if choice_card(ui, "后台启动（收进托盘）", hidden) {
                        hidden = true;
                        changed = true;
                    }
                    if choice_card(ui, "前台启动（显示窗口）", !hidden) {
                        hidden = false;
                        changed = true;
                    }
                    if changed {
                        let mut c = self.st.cfg();
                        c.autostart_hidden = hidden;
                        let _ = c.save();
                        let auto_now = c.autostart;
                        self.st.set_cfg(c);
                        if auto_now {
                            let st = self.st.clone();
                            std::thread::spawn(move || {
                                let ok = crate::win::set_autostart(true, hidden);
                                st.log(if ok {
                                    "自启方式已更新（下次登录生效）"
                                } else {
                                    "自启方式保存了，但注册表更新失败"
                                });
                            });
                        }
                    }
                });
            }
            ui.add_space(8.0);
            let mut notify = self.st.cfg().notify_upload;
            if themed_checkbox(ui, &mut notify, "收到文件时弹系统通知") {
                let mut c = self.st.cfg();
                c.notify_upload = notify;
                let _ = c.save();
                self.st.set_cfg(c);
            }
            let mut notify_msg = self.st.cfg().notify_message;
            if themed_checkbox(ui, &mut notify_msg, "窗口在后台时，收到消息 / 下发结果弹通知") {
                let mut c = self.st.cfg();
                c.notify_message = notify_msg;
                let _ = c.save();
                self.st.set_cfg(c);
            }
        });

        ui.add_space(14.0);
        collapsible_card(ui, Icon::Shield, "管理员与开机自启", "set_admin", false, |ui| {
            let elevated = crate::win::is_elevated();
            ui.horizontal_wrapped(|ui| {
                if elevated {
                    pill(ui, Some(RUNNING), "已以管理员运行");
                } else {
                    pill(ui, Some(WARN), "普通权限");
                }
                if crate::win::autostart_task_cached() {
                    pill(ui, Some(RUNNING), "计划任务（最高权限）");
                } else if self.st.cfg().autostart {
                    pill(ui, Some(WARN), "Run 项（登录可能弹 UAC）");
                } else {
                    pill(ui, None, "开机自启未开启");
                }
            });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new("开机自启优先使用计划任务（最高权限），登录时不弹 UAC。")
                    .size(11.0)
                    .color(MUTED),
            );
            if !elevated {
                ui.add_space(4.0);
                warn_note(ui, "当前没有管理员权限：请点「以管理员身份重启」或以管理员身份打开。");
            }
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if !elevated && primary_btn(ui, "以管理员身份重启").clicked() {
                    match crate::win::relaunch_elevated() {
                        Ok(()) => {
                            self.st.log("正在以管理员身份重启…");
                            crate::win::exit_app();
                        }
                        Err(e) => self.admin_msg = Some((false, e)),
                    }
                }
                if tool_btn(ui, "创建桌面快捷方式").clicked() {
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.admin_rx = Some(rx);
                    std::thread::spawn(move || {
                        let r = crate::win::create_admin_shortcut();
                        let _ = tx.send(match r {
                            Ok(p) => (true, format!("已创建：{p}")),
                            Err(e) => (false, format!("创建快捷方式失败：{e}")),
                        });
                    });
                }
                if tool_btn(ui, "修复开机自启（计划任务）").clicked() {
                    let hidden = self.st.cfg().autostart_hidden;
                    let mut c = self.st.cfg();
                    c.autostart = true;
                    let _ = c.save();
                    self.st.set_cfg(c);
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.admin_rx = Some(rx);
                    std::thread::spawn(move || {
                        let ok = crate::win::set_autostart(true, hidden);
                        let _ = tx.send(if ok {
                            (true, "开机自启已更新（登录时以最高权限启动）".into())
                        } else {
                            (false, "计划任务创建失败，已退回 Run 项；请确认以管理员运行".into())
                        });
                    });
                }
            });
            if let Some((ok, msg)) = &self.admin_msg {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(msg)
                        .size(11.0)
                        .color(if *ok { ACCENT_DEEP } else { CRASHED }),
                );
            }
        });
    }

    fn settings_ui_lock(&mut self, ui: &mut egui::Ui) {
        section_card(ui, Icon::Lock, "界面密码保护", |ui| {
            let cfg = self.st.cfg();
            if cfg.ui_lock.enabled && !cfg.ui_lock.hash.is_empty() {
                pill(ui, Some(RUNNING), "已开启");
                ui.label(
                    egui::RichText::new("每次打开或从托盘恢复窗口都需要输入密码。")
                        .size(11.0)
                        .color(MUTED),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("当前密码").size(11.0).color(MUTED));
                    password_input(ui, &mut self.lock_old_pw, 170.0, "用于修改/关闭");
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("新密码").size(11.0).color(MUTED));
                    password_input(ui, &mut self.lock_new_pw, 150.0, "至少 4 位");
                    ui.label(egui::RichText::new("确认").size(11.0).color(MUTED));
                    password_input(ui, &mut self.lock_new_pw2, 150.0, "再输一次");
                });
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if primary_btn(ui, "修改密码").clicked() {
                        self.save_lock_password(false);
                    }
                    if tool_btn(ui, "立即锁定").clicked() {
                        self.lock_now();
                    }
                    if danger_btn(ui, "关闭密码保护").clicked() {
                        self.save_lock_password(true);
                    }
                });
            } else {
                pill(ui, None, "未开启");
                ui.label(
                    egui::RichText::new("密码只保存加盐哈希，不保存明文。")
                        .size(11.0)
                        .color(MUTED),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("新密码").size(11.0).color(MUTED));
                    password_input(ui, &mut self.lock_new_pw, 180.0, "至少 4 位");
                    ui.label(egui::RichText::new("确认").size(11.0).color(MUTED));
                    password_input(ui, &mut self.lock_new_pw2, 180.0, "再输一次");
                });
                ui.add_space(8.0);
                if primary_btn(ui, "启用密码保护").clicked() {
                    self.save_lock_password(false);
                }
            }
            if let Some((ok, msg)) = &self.lock_msg {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(msg)
                        .size(11.0)
                        .color(if *ok { ACCENT_DEEP } else { CRASHED }),
                );
            }
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(format!(
                    "忘记密码：退出程序后编辑 {}，把 ui_lock.enabled 改成 false。",
                    config::Config::path().display()
                ))
                .size(10.0)
                .color(FAINT),
            );
        });
    }

    /// 保存界面密码：`disable = true` 表示关闭保护（需要当前密码）。
    fn save_lock_password(&mut self, disable: bool) {
        let cfg = self.st.cfg();
        let mut c = cfg.clone();
        let msg = if disable {
            if !c.ui_lock.verify(&self.lock_old_pw) {
                self.lock_msg = Some((false, "当前密码不对，无法关闭密码保护".into()));
                return;
            }
            c.ui_lock.clear();
            (true, "界面密码保护已关闭".to_string())
        } else if c.ui_lock.enabled {
            if !c.ui_lock.verify(&self.lock_old_pw) {
                self.lock_msg = Some((false, "当前密码不对，无法修改".into()));
                return;
            }
            let pw = self.lock_new_pw.trim();
            if pw.len() < config::UI_LOCK_MIN_LEN || pw.len() > config::UI_LOCK_MAX_LEN {
                self.lock_msg = Some((
                    false,
                    format!("新密码长度需在 {}~{} 位之间", config::UI_LOCK_MIN_LEN, config::UI_LOCK_MAX_LEN),
                ));
                return;
            }
            if self.lock_new_pw != self.lock_new_pw2 {
                self.lock_msg = Some((false, "两次输入的新密码不一致".into()));
                return;
            }
            c.ui_lock.set_password(pw);
            (true, "界面密码已更新；下次打开窗口生效".to_string())
        } else {
            let pw = self.lock_new_pw.trim();
            if pw.len() < config::UI_LOCK_MIN_LEN || pw.len() > config::UI_LOCK_MAX_LEN {
                self.lock_msg = Some((
                    false,
                    format!("密码长度需在 {}~{} 位之间", config::UI_LOCK_MIN_LEN, config::UI_LOCK_MAX_LEN),
                ));
                return;
            }
            if self.lock_new_pw != self.lock_new_pw2 {
                self.lock_msg = Some((false, "两次输入的密码不一致".into()));
                return;
            }
            c.ui_lock.set_password(pw);
            (true, "已启用界面密码保护：下次打开窗口生效".to_string())
        };
        match c.save() {
            Ok(_) => {
                self.st.set_cfg(c);
                if disable {
                    self.ui_locked = false;
                }
                self.st.log(&msg.1);
                self.lock_msg = Some(msg);
                self.lock_old_pw.clear();
                self.lock_new_pw.clear();
                self.lock_new_pw2.clear();
            }
            Err(e) => self.lock_msg = Some((false, format!("保存失败：{e}"))),
        }
    }

    fn settings_playback(&mut self, ui: &mut egui::Ui) {
        section_card(ui, Icon::Play, "播放", |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("视频解码").size(11.0).color(MUTED));
                let mut vd = self.st.cfg().video_decoder.clone();
                let mut changed = false;
                for (val, label) in [("auto", "自动"), ("hardware", "硬件"), ("software", "软件")] {
                    if choice_card(ui, label, vd == val) {
                        vd = val.to_string();
                        changed = true;
                    }
                }
                if changed {
                    let mut c = self.st.cfg();
                    c.video_decoder = vd.clone();
                    let _ = c.save();
                    self.st.set_cfg(c);
                    self.st.log(format!("视频解码方式已切换为 {vd}（下次打开预览生效）"));
                }
            });
            ui.label(
                egui::RichText::new("自动：优先硬解，失败回退软解。")
                    .size(10.0)
                    .color(FAINT),
            );
        });
    }

    fn settings_pairing(&mut self, ui: &mut egui::Ui) {
        section_card(ui, Icon::Key, "配对", |ui| {
            ui.horizontal(|ui| {
                if self.show_pair_info {
                    ui.label(
                        egui::RichText::new(&self.st.pair_code())
                            .size(32.0)
                            .color(ACCENT)
                            .strong(),
                    );
                } else {
                    ui.label(
                        egui::RichText::new("配对码已隐藏")
                            .size(20.0)
                            .color(MUTED),
                    );
                }
                ui.add_space(6.0);
                if tool_btn(ui, "刷新").clicked() {
                    self.st.rotate_pair_code("手动刷新");
                    self.st.log("配对码已刷新");
                }
                ui.add_space(6.0);
                if ghost_btn(ui, if self.show_pair_info { "隐藏" } else { "显示" }, ACCENT).clicked() {
                    self.show_pair_info = !self.show_pair_info;
                }
            });
            ui.label(
                egui::RichText::new("6 位字母+数字，大小写不敏感；已配对设备令牌长期有效。")
                    .size(10.0)
                    .color(FAINT),
            );
            ui.label(
                egui::RichText::new("局域网 IP 或端口变化无需重新配对；更换证书才需要。")
                    .size(10.0)
                    .color(FAINT),
            );
        });
    }

    fn settings_logs(&mut self, ui: &mut egui::Ui) {
        section_card(ui, Icon::Doc, "运行日志", |ui| {
            ui.label(
                egui::RichText::new("日志写入本机文件，保留最近 14 天；导出 zip 即可反馈问题。")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.label(
                egui::RichText::new(format!("目录：{}", crate::logging::log_dir().display()))
                    .size(10.0)
                    .color(FAINT),
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if tool_btn(ui, "导出运行日志").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .set_title("导出运行日志")
                        .set_directory(crate::logging::default_export_dir())
                        .set_file_name(crate::logging::default_export_name())
                        .add_filter("Zip 压缩包", &["zip"])
                        .save_file()
                    {
                        let dest = if path.extension().is_none() {
                            path.with_extension("zip")
                        } else {
                            path
                        };
                        match crate::logging::export(&self.st, &dest) {
                            Ok(()) => {
                                self.st.log(format!("运行日志已导出：{}", dest.display()));
                                self.log_export =
                                    Some((true, format!("已导出：{}", dest.display())));
                            }
                            Err(e) => {
                                self.st.log(format!("运行日志导出失败：{e:#}"));
                                self.log_export = Some((false, format!("导出失败：{e:#}")));
                            }
                        }
                    }
                }
                if ghost_btn(ui, "打开日志目录", ACCENT).clicked() {
                    self.open_path_debounced(crate::logging::log_dir().display().to_string());
                }
            });
            if let Some((ok, msg)) = &self.log_export {
                ui.label(
                    egui::RichText::new(msg)
                        .size(11.0)
                        .color(if *ok { RUNNING } else { CRASHED }),
                );
            }
        });
        ui.add_space(14.0);
        section_card(ui, Icon::Chat, "意见反馈", |ui| {
            ui.label(
                egui::RichText::new("将遇到的问题发送至以下邮箱（点击邮箱即可复制）：")
                    .size(12.0)
                    .color(MUTED),
            );
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for email in [
                    "2660241902@qq.com",
                    "patriciajasuary582@gmail.com",
                ] {
                    if email_badge(ui, email).clicked() {
                        ui.output_mut(|o| o.copied_text = email.to_string());
                        self.feedback_msg = Some(format!("已复制邮箱：{email}"));
                    }
                }
            });
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(
                    "邮件格式：标题「httpcore问题反馈」 + 正文说明问题 + 日志附件（可先点上方「导出运行日志」）。",
                )
                .size(11.5)
                .color(INFO),
            );
            ui.label(
                egui::RichText::new("欢迎反馈，邮件由大肥鱼接收，预计处理时间为 72 小时。")
                    .size(11.5)
                    .color(MUTED),
            );
            if let Some(msg) = &self.feedback_msg {
                ui.add_space(4.0);
                ui.label(egui::RichText::new(msg).size(11.0).color(ACCENT_DEEP));
            }
        });
    }

    fn settings_about(&mut self, ui: &mut egui::Ui) {
        section_card(ui, Icon::Info, "关于", |ui| {
            ui.label(
                egui::RichText::new(format!(
                    "HTTPcore v{} · Rust + egui · 协议 v{}",
                    env!("CARGO_PKG_VERSION"),
                    crate::net::PROTO
                ))
                .size(12.0)
                .color(MUTED),
            );
            ui.label(
                egui::RichText::new("支持Windows客户端、手机APP与服务端互联，Windows客户端开发中")
                    .size(12.0)
                    .strong()
                    .color(ACCENT_DEEP),
            );
            ui.label(
                egui::RichText::new("发现：mDNS(_httpcore._tcp) → UDP 广播 → 扫码/手输")
                    .size(10.0)
                    .color(FAINT),
            );
        });
        ui.add_space(14.0);
        let mut do_check = false;
        let mut do_install = false;
        let mut do_dismiss = false;
        let mut open_release = String::new();
        collapsible_card(ui, Icon::Rocket, "更新", "set_update", true, |ui| {
            let cfg = self.st.cfg();
            ui.label(
                egui::RichText::new(
                    "启动时检查一次；勾选后跨本地日期每天再查一次；随时可以手动检查。检查、下载、替换和重启由同目录的 httpcore-updater.exe 子进程完成，配置由主程序管理。",
                )
                .size(11.0)
                .color(MUTED),
            );
            ui.add_space(6.0);
            let mut auto = cfg.update.auto;
            if themed_checkbox(ui, &mut auto, "自动检查更新（每天一次）") {
                let mut c = self.st.cfg();
                c.update.auto = auto;
                match c.save() {
                    Ok(_) => {
                        self.st.set_cfg(c);
                        self.st.log(format!("自动检查更新已{}", if auto { "开启" } else { "关闭" }));
                    }
                    Err(e) => self.about_msg = Some((false, format!("保存失败：{e}"))),
                }
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("镜像").size(11.0).color(MUTED));
                text_input(
                    ui,
                    &mut self.update_mirror,
                    340.0,
                    "https://ghproxy.example（留空 = 直连 GitHub）",
                );
                if tool_btn(ui, "保存镜像").clicked() {
                    let mut c = self.st.cfg();
                    c.update.mirror = self.update_mirror.trim().to_string();
                    match c.save() {
                        Ok(_) => {
                            self.st.set_cfg(c);
                            self.update_msg = Some((true, "镜像地址已保存".into()));
                            self.st.log("更新镜像地址已保存");
                        }
                        Err(e) => self.update_msg = Some((false, format!("保存失败：{e}"))),
                    }
                }
            });
            ui.add_space(6.0);
            let busy = self.update_checking || self.update_installing;
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    if tool_btn(
                        ui,
                        if self.update_checking { "正在检查…" } else { "手动检查更新" },
                    )
                    .clicked()
                    {
                        do_check = true;
                    }
                });
                pill(ui, None, &format!("当前 v{}", env!("CARGO_PKG_VERSION")));
                if self.update_installing {
                    pill(ui, Some(WARN), "更新子进程工作中");
                }
                if let Some((ok, msg)) = &self.update_msg {
                    ui.label(
                        egui::RichText::new(msg)
                            .size(10.5)
                            .color(if *ok { ACCENT_DEEP } else { CRASHED }),
                    );
                }
            });
            if let Some(chk) = self.update_latest.clone() {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if chk.newer {
                        pill(ui, Some(RUNNING), &format!("发现新版本 v{}", chk.latest));
                        ui.add_enabled_ui(!busy, |ui| {
                            if primary_btn(ui, "立即更新").clicked() {
                                do_install = true;
                            }
                        });
                        if self.update_dismissed_version != chk.latest
                            && tool_btn(ui, "暂不更新").clicked()
                        {
                            do_dismiss = true;
                        }
                    } else {
                        pill(ui, None, &format!("已是最新 v{}", chk.latest));
                    }
                    if tool_btn(ui, "打开发布页").clicked() {
                        open_release = chk.release_url.clone();
                    }
                });
                if chk.newer && !chk.notes.is_empty() {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(&chk.notes).size(10.5).color(MUTED));
                }
            }
            if find_updater_exe().is_none() {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new("未找到更新程序 httpcore-updater.exe：请把它放在主程序同一目录。")
                        .size(11.0)
                        .color(WARN_DEEP),
                );
            }
            if cfg.update.last_check_ms > 0 {
                ui.label(
                    egui::RichText::new(format!(
                        "上次检查 {} · 上次版本 {}",
                        hm(cfg.update.last_check_ms),
                        if cfg.update.last_version.is_empty() {
                            "-"
                        } else {
                            &cfg.update.last_version
                        }
                    ))
                    .size(10.0)
                    .color(FAINT),
                );
            }
            if let Some((ok, msg)) = &self.about_msg {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(msg)
                        .size(10.5)
                        .color(if *ok { ACCENT_DEEP } else { CRASHED }),
                );
            }
        });
        if do_dismiss {
            if let Some(chk) = &self.update_latest {
                self.update_dismissed_version = chk.latest.clone();
                self.update_popup = None;
                self.update_msg = Some((
                    true,
                    format!("已暂缓更新到 v{}，可随时手动更新", chk.latest),
                ));
            }
        }
        if !open_release.is_empty() {
            crate::win::open_path(open_release);
        }
        if do_check {
            self.start_update_check(true);
        }
        if do_install {
            if let Some(chk) = self.update_latest.clone() {
                self.start_update_install(chk);
            }
        }
        ui.add_space(14.0);
        collapsible_card(ui, Icon::Shield, "使用条款", "set_terms", false, |ui| {
            let cfg = self.st.cfg();
            let ok = cfg.terms.accepted && cfg.terms.accepted_version >= crate::terms::VERSION;
            ui.horizontal(|ui| {
                if ok {
                    pill(ui, Some(RUNNING), &format!("已同意 v{}", cfg.terms.accepted_version));
                } else {
                    pill(ui, Some(WARN), "尚未同意");
                }
                if cfg.terms.accepted_ms > 0 {
                    ui.label(
                        egui::RichText::new(format!("同意时间 {}", hm(cfg.terms.accepted_ms)))
                            .size(10.0)
                            .color(FAINT),
                    );
                }
            });
            ui.label(
                egui::RichText::new(
                    "文件共享、远程桌面与公网穿透都可能让别人访问这台电脑；不同意条款时程序会直接退出。",
                )
                .size(10.5)
                .color(MUTED),
            );
            ui.add_space(6.0);
            if tool_btn(ui, "查看条款正文").clicked() {
                // 条款正文编进了 exe；写到 data 目录再交给系统默认程序打开，
                // 免得发布包里找不到 docs/TERMS.md 就打不开。
                let p = crate::config::data_dir().join("TERMS.md");
                match std::fs::write(&p, crate::terms::TEXT) {
                    Ok(_) => {
                        let _ = open::that(&p);
                    }
                    Err(e) => self.about_msg = Some((false, format!("写出条款失败：{e}"))),
                }
            }
        });
        ui.add_space(14.0);
        section_card(ui, Icon::Gear, "程序", |ui| {
            ui.label(
                egui::RichText::new("关闭窗口只会收进托盘；要结束进程请点下面的按钮。")
                    .size(11.0)
                    .color(MUTED),
            );
            ui.add_space(8.0);
            if danger_btn(ui, "退出 HTTPcore").clicked() {
                self.st.log("用户从设置页退出 HTTPcore");
                if let Some(t) = &self.tray {
                    crate::tray::hide(t);
                }
                crate::tunnel::kill_global_frp();
                self.quit = true;
                crate::win::exit_app();
            }
        });
    }
}
#[derive(Clone)]
struct Props {
    name: String,
    path: String,
    is_dir: bool,
    size: u64,
    mtime: i64,
    readonly: bool,
    kind: String,
}

enum FileMenuAction {
    Open,
    OpenDir,
    Props(Props),
    Rename,
    Select,
    Delete,
    Extract,
    /// 把文件/文件夹（或多选）下发给已配对的手机
    Push,
}

#[derive(Default)]
struct MediaCtl {
    toggle: bool,
    replay: bool,
    seek: Option<f32>,
    skip: Option<i64>,
    volume: Option<f32>,
}

/// 文件/文件夹图标（用画的，不用 emoji——中文字体里 emoji 经常显示成方块）。
/// 尺寸自适应，列表和更大的平铺卡片共用。
fn paint_file_icon(p: &egui::Painter, rect: egui::Rect, is_dir: bool) {
    let w = rect.width();
    let h = rect.height();
    if is_dir {
        let tab = egui::Rect::from_min_size(
            rect.min + egui::vec2(w * 0.05, h * 0.06),
            egui::vec2(w * 0.42, h * 0.22),
        );
        let body = egui::Rect::from_min_size(
            rect.min + egui::vec2(0.0, h * 0.23),
            egui::vec2(w * 0.92, h * 0.70),
        );
        p.rect_filled(tab, 2.0, ACCENT);
        p.rect_filled(body, 3.0, ACCENT);
        p.rect_stroke(body, 3.0, egui::Stroke::new(1.0, ACCENT_DEEP));
    } else {
        let body = egui::Rect::from_min_max(
            rect.min + egui::vec2(w * 0.18, h * 0.05),
            rect.max - egui::vec2(w * 0.05, 0.0),
        );
        p.rect_filled(body, 2.0, MINT);
        p.rect_stroke(body, 2.0, egui::Stroke::new(1.0, CARD_STROKE));
        let f1 = body.left_top() + egui::vec2(body.width() * 0.36, body.height() * 0.11);
        let f2 = body.left_top() + egui::vec2(body.width() * 0.55, body.height() * 0.28);
        p.line_segment([f1, f2], egui::Stroke::new(1.0, FAINT));
        p.line_segment(
            [f2, body.right_top() + egui::vec2(-body.width() * 0.09, body.height() * 0.28)],
            egui::Stroke::new(1.0, FAINT),
        );
    }
}

fn file_kind_icon(ui: &mut egui::Ui, is_dir: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(22.0, 18.0), egui::Sense::click());
    paint_file_icon(ui.painter(), rect, is_dir);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn paint_checkbox(p: &egui::Painter, rect: egui::Rect, checked: bool) {
    p.rect_filled(rect, 4.0, if checked { ACCENT } else { CARD });
    p.rect_stroke(
        rect,
        4.0,
        egui::Stroke::new(1.5, if checked { ACCENT } else { CARD_STROKE }),
    );
    if checked {
        let s = rect.width();
        p.line_segment(
            [
                rect.left_top() + egui::vec2(s * 0.22, s * 0.52),
                rect.left_top() + egui::vec2(s * 0.43, s * 0.72),
            ],
            egui::Stroke::new(2.0, egui::Color32::WHITE),
        );
        p.line_segment(
            [
                rect.left_top() + egui::vec2(s * 0.43, s * 0.72),
                rect.left_top() + egui::vec2(s * 0.80, s * 0.28),
            ],
            egui::Stroke::new(2.0, egui::Color32::WHITE),
        );
    }
}

/// 列表 / 平铺视图切换按钮，只用图标。
fn file_view_button(ui: &mut egui::Ui, view: FileView, active: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(36.0, 30.0), egui::Sense::click());
    let p = ui.painter();
    if active || resp.hovered() {
        p.rect_filled(rect, 8.0, if active { ACCENT } else { MINT });
    }
    let color = if active { egui::Color32::WHITE } else { MUTED };
    let c = rect.center();
    match view {
        FileView::List => {
            for dy in [-6.0, 0.0, 6.0] {
                p.circle_filled(egui::pos2(c.x - 7.0, c.y + dy), 1.4, color);
                p.line_segment(
                    [egui::pos2(c.x - 3.0, c.y + dy), egui::pos2(c.x + 8.0, c.y + dy)],
                    egui::Stroke::new(2.0, color),
                );
            }
        }
        FileView::Grid => {
            for dx in [-6.0, 1.0] {
                for dy in [-6.0, 1.0] {
                    p.rect_filled(
                        egui::Rect::from_min_size(
                            egui::pos2(c.x + dx, c.y + dy),
                            egui::vec2(5.0, 5.0),
                        ),
                        1.5,
                        color,
                    );
                }
            }
        }
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn file_context_menu(
    ui: &mut egui::Ui,
    abs: &std::path::Path,
    props: &Props,
    in_category: bool,
) -> Option<FileMenuAction> {
    let mut action = None;
    if ui.button(if props.is_dir { "打开文件夹" } else { "预览文件" }).clicked() {
        action = Some(FileMenuAction::Open);
        ui.close_menu();
    }
    if in_category && ui.button("打开所在目录").clicked() {
        action = Some(FileMenuAction::OpenDir);
        ui.close_menu();
    }
    if ui.button("打开文件所在位置").clicked() {
        crate::win::reveal_in_explorer(&abs.to_string_lossy());
        ui.close_menu();
    }
    if ui.button("查看属性").clicked() {
        action = Some(FileMenuAction::Props(props.clone()));
        ui.close_menu();
    }
    // 电脑 → 手机：直接下发给已配对设备，不需要数据线，也不先打包。
    if ui.button("下载到设备…").clicked() {
        action = Some(FileMenuAction::Push);
        ui.close_menu();
    }
    if !props.is_dir && (props.kind == "archive" || crate::archive::detect(abs).is_some()) {
        let label = if crate::archive::looks_split(abs) {
            "解压到当前目录（分卷）"
        } else {
            "解压到当前目录"
        };
        if ui.button(label).clicked() {
            action = Some(FileMenuAction::Extract);
            ui.close_menu();
        }
    }
    if ui.button("重命名").clicked() {
        action = Some(FileMenuAction::Rename);
        ui.close_menu();
    }
    ui.separator();
    if ui.button("多选").clicked() {
        action = Some(FileMenuAction::Select);
        ui.close_menu();
    }
    if ui
        .button(egui::RichText::new("删除").color(CRASHED))
        .clicked()
    {
        action = Some(FileMenuAction::Delete);
        ui.close_menu();
    }
    action
}

fn kind_badge(ui: &mut egui::Ui, kind: &str) {    let (label, color) = match kind {
        "image" => ("图片", ACCENT_DEEP),
        "audio" => ("音频", ACCENT_DEEP),
        "video" => ("视频", ACCENT_DEEP),
        "text" => ("文本", ACCENT_DEEP),
        _ => ("文件", MUTED),
    };
    egui::Frame::none()
        .fill(MINT)
        .stroke(egui::Stroke::new(1.0, CARD_STROKE))
        .rounding(egui::Rounding::same(20.0))
        .inner_margin(egui::Margin::symmetric(10.0, 4.0))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(label).size(11.0).color(color));
        });
}

/// 主题化进度条（可点击/拖动跳转）。返回用户选定的比例（0..1）。
fn seek_bar(ui: &mut egui::Ui, frac: f32, enabled: bool) -> Option<f32> {
    let width = ui.available_width().max(120.0);
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(width, 24.0),
        if enabled { egui::Sense::click_and_drag() } else { egui::Sense::hover() },
    );
    let track = egui::Rect::from_center_size(rect.center(), egui::vec2(rect.width(), 6.0));
    let painter = ui.painter();
    painter.rect_filled(track, 3.0, MINT);
    let hover = enabled && (resp.hovered() || resp.dragged());
    let pointer_frac = resp
        .interact_pointer_pos()
        .map(|pos| ((pos.x - track.left()) / track.width()).clamp(0.0, 1.0));
    let shown = if resp.dragged() { pointer_frac.unwrap_or(frac) } else { frac };
    let fill = egui::Rect::from_min_size(track.min, egui::vec2(track.width() * shown, track.height()));
    painter.rect_filled(fill, 3.0, ACCENT);
    let thumb_x = track.left() + track.width() * shown;
    let thumb_r = if hover || resp.dragged() { 7.0 } else { 5.0 };
    painter.circle_filled(egui::pos2(thumb_x, track.center().y), thumb_r, CARD);
    painter.circle_stroke(
        egui::pos2(thumb_x, track.center().y),
        thumb_r,
        egui::Stroke::new(2.0, ACCENT),
    );
    if hover {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if enabled && (resp.drag_stopped() || resp.clicked()) {
        pointer_frac
    } else {
        None
    }
}

fn play_pause_button(ui: &mut egui::Ui, playing: bool, enabled: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(54.0, 54.0), egui::Sense::click());
    let bg = if !enabled {
        FAINT
    } else if resp.hovered() {
        ACCENT_DEEP
    } else {
        ACCENT
    };
    let painter = ui.painter();
    painter.circle_filled(rect.center(), 27.0, bg);
    painter.circle_stroke(rect.center(), 27.0, egui::Stroke::new(1.0, CARD_STROKE));
    if playing {
        let c = rect.center();
        painter.rect_filled(
            egui::Rect::from_center_size(c + egui::vec2(-6.0, 0.0), egui::vec2(4.5, 18.0)),
            2.0,
            egui::Color32::WHITE,
        );
        painter.rect_filled(
            egui::Rect::from_center_size(c + egui::vec2(6.0, 0.0), egui::vec2(4.5, 18.0)),
            2.0,
            egui::Color32::WHITE,
        );
    } else {
        let c = rect.center();
        painter.add(egui::Shape::convex_polygon(
            vec![
                c + egui::vec2(-6.0, -10.0),
                c + egui::vec2(-6.0, 10.0),
                c + egui::vec2(11.0, 0.0),
            ],
            egui::Color32::WHITE,
            egui::Stroke::NONE,
        ));
    }
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn fmt_duration(d: Duration) -> String {
    let secs = d.as_secs();
    if secs >= 3600 {
        format!("{:02}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

fn link_label(ui: &mut egui::Ui, text: &str, max_w: f32, color: egui::Color32) -> egui::Response {
    let font = egui::FontId::proportional(14.0);
    let full_w = ui.fonts(|f| f.layout_no_wrap(text.to_owned(), font, color).size().x);
    let w = full_w.min(max_w).max(24.0);
    let resp = ui.add_sized(
        [w, 18.0],
        egui::Label::new(egui::RichText::new(text).size(14.0).color(color))
            .truncate()
            .sense(egui::Sense::click()),
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        let r = resp.rect;
        ui.painter().line_segment(
            [
                egui::pos2(r.left(), r.bottom() - 1.0),
                egui::pos2(r.right(), r.bottom() - 1.0),
            ],
            egui::Stroke::new(1.0, color),
        );
    }
    resp
}

/// 把文件名里命中的搜索关键字涂成高亮底色（搜索结果专用）。
fn highlight_job(text: &str, needle: &str, size: f32, color: egui::Color32, max_w: f32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = max_w;
    let normal = egui::TextFormat {
        font_id: egui::FontId::proportional(size),
        color,
        ..Default::default()
    };
    let lt = text.to_lowercase();
    let ln = needle.trim().to_lowercase();
    // 大小写转换不改变长度时才能安全地按字节切片（中文/ASCII 都满足）
    if ln.is_empty() || lt.len() != text.len() {
        job.append(text, 0.0, normal);
        return job;
    }
    let hit = egui::TextFormat {
        font_id: egui::FontId::proportional(size),
        color: ACCENT_DEEP,
        background: egui::Color32::from_rgb(255, 235, 158),
        ..Default::default()
    };
    let mut idx = 0usize;
    while idx < text.len() {
        match lt[idx..].find(&ln) {
            Some(rel) => {
                let start = idx + rel;
                let end = start + ln.len();
                if !text.is_char_boundary(start) || !text.is_char_boundary(end) {
                    job.append(&text[idx..], 0.0, normal);
                    return job;
                }
                if start > idx {
                    job.append(&text[idx..start], 0.0, normal.clone());
                }
                job.append(&text[start..end], 0.0, hit.clone());
                idx = end;
            }
            None => {
                job.append(&text[idx..], 0.0, normal);
                return job;
            }
        }
    }
    job
}

fn link_label_hl(
    ui: &mut egui::Ui,
    text: &str,
    max_w: f32,
    color: egui::Color32,
    hl: Option<&str>,
) -> egui::Response {
    let Some(needle) = hl.map(|s| s.trim()).filter(|s| !s.is_empty()) else {
        return link_label(ui, text, max_w, color);
    };
    let job = highlight_job(text, needle, 14.0, color, max_w);
    let resp = ui.add_sized(
        [max_w, 18.0],
        egui::Label::new(job).truncate().sense(egui::Sense::click()),
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        let r = resp.rect;
        ui.painter().line_segment(
            [
                egui::pos2(r.left(), r.bottom() - 1.0),
                egui::pos2(r.right(), r.bottom() - 1.0),
            ],
            egui::Stroke::new(1.0, color),
        );
    }
    resp
}
fn parent_of(path: &str) -> String {
    let mut parts: Vec<&str> = path.split('/').collect();
    parts.pop();
    parts.join("/")
}

fn short_time(ms: i64) -> String {
    if ms <= 0 {
        return "-".into();
    }
    crate::state::fmt_local(ms, true, false)
}

fn hm(ts_ms: i64) -> String {
    if ts_ms <= 0 {
        return "-".into();
    }
    crate::state::fmt_local(ts_ms, true, false)
}

/// 更新子进程（无界面）查找：主程序同目录的 httpcore-updater.exe，
/// 或发布包里的 HTTPcore-Updater-<版本>.exe（优先 updater，兼容旧名 Manager）。
fn find_updater_exe() -> Option<std::path::PathBuf> {
    let dir = crate::config::app_dir();
    let exact = dir.join(crate::update::UPDATER_EXE);
    if exact.is_file() {
        return Some(clean_path(exact));
    }
    // 优先 updater，其次兼容之前发布过的 Manager 命名；同优先级取最新改过的。
    let mut best: Option<(u8, u64, std::path::PathBuf)> = None;
    let rd = std::fs::read_dir(&dir).ok()?;
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_file() {
            continue;
        }
        let name = p
            .file_name()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if !name.ends_with(".exe") {
            continue;
        }
        let prio = if name.contains("updater") {
            2u8
        } else if name.contains("manager") {
            1u8
        } else {
            continue;
        };
        let mtime = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let better = match &best {
            None => true,
            Some((bp, bt, _)) => prio > *bp || (prio == *bp && mtime > *bt),
        };
        if better {
            best = Some((prio, mtime, p));
        }
    }
    best.map(|(_, _, p)| clean_path(p))
}

/// 去掉 `\\?\` 前缀并规范化路径（和子进程路径参数保持一致）。
fn clean_path(p: std::path::PathBuf) -> std::path::PathBuf {
    let canon = std::fs::canonicalize(&p).unwrap_or(p);
    let s = canon.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        std::path::PathBuf::from(rest)
    } else {
        canon
    }
}

fn quiet_command(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
}

fn last_json_line<T: serde::de::DeserializeOwned>(text: &str) -> Option<T> {
    text.lines()
        .rev()
        .find(|l| l.trim_start().starts_with('{'))
        .and_then(|l| serde_json::from_str(l.trim()).ok())
}

fn short_err_text(s: &str) -> String {
    s.lines()
        .next()
        .unwrap_or("")
        .trim()
        .chars()
        .take(180)
        .collect()
}

fn run_updater_check(
    updater: &std::path::Path,
    mirror: &str,
) -> Result<crate::update::UpdateCheck, String> {
    let mut cmd = std::process::Command::new(updater);
    cmd.arg("--check").arg("--mirror").arg(mirror);
    quiet_command(&mut cmd);
    let out = cmd
        .output()
        .map_err(|e| format!("启动更新子进程失败：{e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    if let Some(reply) = last_json_line::<crate::update::CheckReply>(&stdout) {
        if reply.ok {
            return reply.data.ok_or_else(|| "更新子进程没有返回版本信息".to_string());
        }
        if !reply.error.trim().is_empty() {
            return Err(reply.error);
        }
    }
    Err(format!(
        "更新子进程返回无法解析（退出码 {}）：{}",
        out.status.code().unwrap_or(-1),
        short_err_text(&stderr)
    ))
}

fn run_updater_install(
    updater: &std::path::Path,
    url: &str,
    digest: &str,
    target: &std::path::Path,
    home: &std::path::Path,
    hidden: bool,
) -> Result<(), String> {
    let mut cmd = std::process::Command::new(updater);
    cmd.arg("--install")
        .arg("--url")
        .arg(url)
        .arg("--digest")
        .arg(digest)
        .arg("--target")
        .arg(target)
        .arg("--pid")
        .arg(std::process::id().to_string())
        .arg("--home")
        .arg(home);
    if hidden {
        cmd.arg("--hidden");
    }
    quiet_command(&mut cmd);
    let out = cmd
        .output()
        .map_err(|e| format!("启动更新子进程失败：{e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    if let Some(reply) = last_json_line::<crate::update::OpReply>(&stdout) {
        if reply.ok {
            return Ok(());
        }
        if !reply.error.trim().is_empty() {
            return Err(reply.error);
        }
        if !reply.message.trim().is_empty() {
            return Err(reply.message);
        }
    }
    Err(format!(
        "更新子进程没有返回结果（退出码 {}）：{}",
        out.status.code().unwrap_or(-1),
        short_err_text(&stderr)
    ))
}

/// 两个时间戳是否落在同一个本地日历日（自动检查按「跨日期」触发）。
fn same_local_day(a_ms: i64, b_ms: i64) -> bool {
    if a_ms <= 0 || b_ms <= 0 {
        return false;
    }
    let a = crate::state::fmt_local(a_ms, true, true);
    let b = crate::state::fmt_local(b_ms, true, true);
    a.len() >= 10 && b.len() >= 10 && &a[..10] == &b[..10]
}

/// 手机发来的、比已读线新的消息数（侧栏「消息」数字气泡用）。
/// 总未读：每台设备一条已读线（旧版消息用空 key）。
fn unread_total(msgs: &[Message], read_by_dev: &std::collections::HashMap<String, u64>) -> usize {
    msgs.iter()
        .filter(|m| {
            m.from == "android" && m.id > *read_by_dev.get(&m.device_id).unwrap_or(&0)
        })
        .count()
}

#[cfg(test)]
mod drop_copy_tests {
    use super::{copy_dir_recursive, unique_drop_dest};

    #[test]
    fn copies_folder_recursively_and_dedupes_name() {
        let base = std::env::temp_dir().join(format!("httpcore-drop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let src = base.join("src");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("a.txt"), b"a").unwrap();
        std::fs::write(src.join("sub/b.txt"), b"b").unwrap();

        let dst_root = base.join("dst");
        std::fs::create_dir_all(&dst_root).unwrap();
        let first = unique_drop_dest(&dst_root, "src", true);
        let mut copied = 0;
        copy_dir_recursive(&src, &first, &mut copied).unwrap();
        assert_eq!(copied, 2);
        assert_eq!(std::fs::read(first.join("sub/b.txt")).unwrap(), b"b");

        let second = unique_drop_dest(&dst_root, "src", true);
        assert_eq!(second.file_name().unwrap(), "src (1)");
        let _ = std::fs::remove_dir_all(&base);
    }
}

fn human_size(n: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{}{}", n, U[i])
    } else {
        format!("{v:.1}{}", U[i])
    }
}


#[cfg(test)]
mod sidebar_metrics_tests {
    use super::sidebar_metrics;

    #[test]
    fn fits_all_eight_nav_items_at_min_window() {
        // 最小窗口 980x640 时侧栏可用高度约 340pt
        let (footer, nav_h, btn) = sidebar_metrics(340.0, 8.0);
        assert!(!footer, "矮窗口下底部装饰文案必须让位");
        assert!(btn >= 34.0, "按钮不能压到点不中");
        assert!(
            8.0 * btn + 7.0 * 8.0 <= nav_h + 0.01,
            "8 个导航项必须完整装下，不能裁掉「设置」"
        );
    }

    #[test]
    fn keeps_footer_at_normal_height() {
        let (footer, nav_h, btn) = sidebar_metrics(520.0, 8.0);
        assert!(footer, "正常窗口高度保留底部文案");
        assert_eq!(btn, 44.0, "空间够就别压扁按钮");
        assert!(8.0 * 44.0 + 7.0 * 8.0 <= nav_h);
    }

    #[test]
    fn very_short_window_still_keeps_buttons_tappable() {
        let (footer, _, btn) = sidebar_metrics(160.0, 8.0);
        assert!(!footer);
        assert_eq!(btn, 34.0);
    }
}

#[cfg(test)]
mod checkbox_hit_tests {
    //! 复现用户反馈：点复选框本身没反应，要往下挪一点才能勾上。
    //!
    //! 根因：`ui.interact(..., ui.next_auto_id(), ...)` 拿到的 id 并不会让
    //! 自增号前进，紧接着创建的下一个控件会拿到同一个 id，于是交互矩形被
    //! 后面的控件顶替（往往在复选框下方），点方框就落空了。
    use super::*;

    fn find_box(shapes: Vec<egui::epaint::ClippedShape>) -> Option<egui::Rect> {
        for c in shapes {
            if let egui::Shape::Rect(r) = c.shape {
                if (r.rect.width() - 18.0).abs() < 0.5 && (r.rect.height() - 18.0).abs() < 0.5 {
                    return Some(r.rect);
                }
            }
        }
        None
    }

    fn screen() -> egui::RawInput {
        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(420.0, 200.0),
        ));
        raw
    }

    fn draw(ctx: &egui::Context, checked: &mut bool, raw: egui::RawInput) -> egui::FullOutput {
        ctx.run(raw, |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::none())
                .show(ctx, |ui| {
                    let _ = themed_checkbox(ui, checked, "允许");
                    // 生产布局里复选框后面一定还有其他控件；这里紧跟一个输入框，
                    // 正是「下一个控件抢走同一个 id」的条件。
                    let mut s = String::new();
                    ui.add(egui::TextEdit::singleline(&mut s).desired_width(160.0));
                });
        })
    }

    #[test]
    fn clicking_the_box_itself_toggles() {
        let ctx = egui::Context::default();
        let mut checked = false;
        let out = draw(&ctx, &mut checked, screen());
        let b = find_box(out.shapes).expect("第一帧应该画出 18x18 的复选框");
        let p = b.center();

        let mut press = screen();
        press.events.push(egui::Event::PointerMoved(p));
        press.events.push(egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::default(),
        });
        draw(&ctx, &mut checked, press);

        let mut release = screen();
        release.events.push(egui::Event::PointerMoved(p));
        release.events.push(egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        });
        draw(&ctx, &mut checked, release);

        assert!(checked, "点在复选框方框正中间就应该能勾上，不需要往下挪");
    }
}

#[cfg(test)]
mod hover_style_tests {
    //! 按钮悬停反馈的回归测试（不需要开窗口）。
    //!
    //! 背景：以前所有按钮都用 `Button::fill(固定色)`，egui 里是
    //! `frame_fill = fill.unwrap_or(状态色)`，显式 fill 把悬停状态色盖掉了，
    //! 于是「用系统播放器打开」这种透明底 ghost 按钮悬停时一点变化都没有。
    //! 这里用 egui 的离屏渲染跑两帧（带/不带指针），检查画出来的顶点颜色里
    //! 有没有薄荷底（悬停填充）。
    use super::*;

    fn vertices(with_hover: bool) -> Vec<egui::Color32> {
        let ctx = egui::Context::default();
        let mut btn_rect = egui::Rect::NOTHING;
        let mut colors = Vec::new();
        for frame in 0..2 {
            let mut raw = egui::RawInput::default();
            raw.screen_rect = Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(420.0, 180.0),
            ));
            if with_hover && frame == 1 {
                raw.events
                    .push(egui::Event::PointerMoved(btn_rect.center()));
            }
            let out = ctx.run(raw, |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::none())
                    .show(ctx, |ui| {
                        let r = ghost_btn(ui, "用系统播放器打开", MUTED);
                        btn_rect = r.rect;
                        // 第二帧里按钮应该已经是 hovered
                        if with_hover && frame == 1 && r.hovered() {
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(egui::Id::new("hc_hover_seen"), true)
                            });
                        }
                    });
            });
            colors = ctx
                .tessellate(out.shapes, out.pixels_per_point)
                .into_iter()
                .filter_map(|p| match p.primitive {
                    egui::epaint::Primitive::Mesh(m) => {
                        Some(m.vertices.into_iter().map(|v| v.color).collect::<Vec<_>>())
                    }
                    _ => None,
                })
                .flatten()
                .collect();
        }
        colors
    }

    #[test]
    fn ghost_button_gets_mint_fill_on_hover() {
        let flat = vertices(false);
        let hover = vertices(true);
        assert!(!flat.is_empty(), "第一帧应该有绘制内容");
        assert!(
            !flat.iter().any(|c| *c == MINT),
            "不悬停时 ghost 按钮应该是透明的（不能有薄荷底）"
        );
        assert!(
            hover.iter().any(|c| *c == MINT),
            "悬停时必须画出薄荷底，否则用户看不出能点"
        );
    }
}

#[cfg(test)]
mod unread_tests {
    use super::unread_total;
    use crate::db::Message;
    use std::collections::HashMap;

    fn m(id: u64, from: &str, dev: &str) -> Message {
        Message {
            id,
            ts: id as i64,
            from: from.into(),
            device: String::new(),
            device_id: dev.into(),
            kind: "text".into(),
            text: Some("x".into()),
            file: None,
            push: None,
        }
    }

    #[test]
    fn counts_only_new_phone_messages_per_device() {
        let msgs = vec![
            m(1, "pc", "phoneA"),
            m(2, "android", "phoneA"),
            m(3, "android", "phoneA"),
            m(4, "server", "phoneA"),
            m(5, "android", "phoneB"),
        ];
        let mut read = HashMap::new();
        read.insert("phoneA".to_string(), 1u64);
        // A 有 2 条未读，B 全部未读（1 条）
        assert_eq!(unread_total(&msgs, &read), 3);
        read.insert("phoneA".to_string(), 4);
        read.insert("phoneB".to_string(), 5);
        assert_eq!(unread_total(&msgs, &read), 0);
        // 自己（pc）发的、系统消息永远不算未读
        assert_eq!(unread_total(&msgs[..2], &read), 0);
    }
}

#[cfg(test)]
mod message_select_tests {
    //! 消息正文「鼠标选中几个字再复制」的回归测试（不需要开窗口）。
    use super::*;
    use egui::TextBuffer as _;

    fn mid() -> egui::Id {
        egui::Id::new("hc_test_msg_text")
    }

    fn screen() -> egui::RawInput {
        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(520.0, 200.0),
        ));
        raw
    }

    fn draw(ctx: &egui::Context, text: &str, raw: egui::RawInput) -> egui::FullOutput {
        ctx.run(raw, |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::none())
                .show(ctx, |ui| {
                    let mut ro = ReadOnlyText(text);
                    ui.add(
                        egui::TextEdit::multiline(&mut ro)
                            .id(mid())
                            .font(egui::FontId::proportional(14.0))
                            .text_color(INFO)
                            .frame(false)
                            .margin(egui::Margin::same(0.0))
                            .desired_width(400.0)
                            .desired_rows(1),
                    );
                });
        })
    }

    fn set_selection(ctx: &egui::Context, start: usize, end: usize) {
        let mut st = egui::TextEdit::load_state(ctx, mid()).unwrap_or_default();
        st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(start),
            egui::text::CCursor::new(end),
        )));
        egui::TextEdit::store_state(ctx, mid(), st);
    }

    #[test]
    fn read_only_buffer_cannot_be_edited() {
        let text = "abcdef";
        let mut ro = ReadOnlyText(text);
        assert!(!ro.is_mutable());
        assert_eq!(ro.insert_text("X", 0), 0);
        ro.delete_char_range(0..1);
        assert_eq!(ro.as_str(), text);
    }

    #[test]
    fn selection_maps_to_character_range() {
        let ctx = egui::Context::default();
        let text = "abcdef";
        draw(&ctx, text, screen());
        set_selection(&ctx, 2, 5);
        assert_eq!(
            selected_message_text(&ctx, mid(), text).as_deref(),
            Some("cde"),
            "选区 2..5 应该正好是 cde（字符索引，不是字节）"
        );
    }

    #[test]
    fn copy_event_copies_only_selected_text() {
        let ctx = egui::Context::default();
        let text = "abcdef";
        draw(&ctx, text, screen());
        set_selection(&ctx, 1, 3);
        ctx.memory_mut(|m| m.request_focus(mid()));
        let mut raw = screen();
        raw.events.push(egui::Event::Copy);
        let out = draw(&ctx, text, raw);
        assert_eq!(
            out.platform_output.copied_text, "bc",
            "Ctrl+C 只应复制选中的两个字，而不是整条消息"
        );
    }
}

#[cfg(test)]
mod message_link_tests {
    use super::*;

    #[test]
    fn link_spans_trims_sentence_punctuation() {
        let t = "看这个 https://example.com/a?x=1，还有 http://b.cn/x。";
        let spans = link_spans(t);
        assert_eq!(spans.len(), 2, "两个链接都要识别：{spans:?}");
        assert_eq!(spans[0].2, "https://example.com/a?x=1");
        assert_eq!(spans[1].2, "http://b.cn/x");
        for (a, b, url) in &spans {
            let got: String = t.chars().skip(*a).take(b - a).collect();
            assert_eq!(&got, url, "字符索引必须能原样切回链接");
        }
    }

    #[test]
    fn link_rects_stay_inside_galley() {
        let ctx = egui::Context::default();
        // 字体是第一次 run 之后才装好的
        ctx.run(egui::RawInput::default(), |_| {});
        let text = "前缀 https://example.com/abc 后缀";
        let galley = ctx.fonts(|f| {
            f.layout(
                text.to_owned(),
                egui::FontId::proportional(14.0),
                INFO,
                400.0,
            )
        });
        let spans = link_spans(text);
        assert_eq!(spans.len(), 1);
        let a = spans[0].0;
        let b = spans[0].1;
        let rects = link_rects(&galley, egui::pos2(10.0, 20.0), a, b);
        assert!(!rects.is_empty(), "链接应该有可下划线/可点击的矩形");
        for r in rects {
            assert!(r.left() >= 10.0 && r.right() <= 410.0);
            assert!(r.height() > 0.0);
        }
    }

    #[test]
    fn right_click_keeps_selection() {
        // 复现用户反馈：选好字后右键，TextEdit 默认把选区收成光标，菜单里啥也复制不到。
        // 修复办法是在右键按下的同一帧把选区放回去。
        let ctx = egui::Context::default();
        let id = egui::Id::new("hc_right_click_keep");
        let text = "abcdef";
        let mut rect = egui::Rect::NOTHING;

        let mut screen = egui::RawInput::default();
        screen.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(420.0, 120.0),
        ));
        ctx.run(screen.clone(), |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::none())
                .show(ctx, |ui| {
                    let mut ro = ReadOnlyText(text);
                    let r = ui.add(
                        egui::TextEdit::multiline(&mut ro)
                            .id(id)
                            .font(egui::FontId::proportional(14.0))
                            .frame(false)
                            .margin(egui::Margin::same(0.0))
                            .desired_width(400.0)
                            .desired_rows(1),
                    );
                    rect = r.rect;
                });
        });

        let mut st = egui::TextEdit::load_state(&ctx, id).unwrap_or_default();
        st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(1),
            egui::text::CCursor::new(4),
        )));
        egui::TextEdit::store_state(&ctx, id, st);
        ctx.memory_mut(|m| m.request_focus(id));

        let pos = rect.center();
        let mut press = screen.clone();
        press.events.push(egui::Event::PointerMoved(pos));
        press.events.push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed: true,
            modifiers: egui::Modifiers::default(),
        });
        ctx.run(press, |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::none())
                .show(ctx, |ui| {
                    let before = egui::TextEdit::load_state(ctx, id)
                        .and_then(|s| s.cursor.char_range());
                    let mut ro = ReadOnlyText(text);
                    let r = ui.add(
                        egui::TextEdit::multiline(&mut ro)
                            .id(id)
                            .font(egui::FontId::proportional(14.0))
                            .frame(false)
                            .margin(egui::Margin::same(0.0))
                            .desired_width(400.0)
                            .desired_rows(1),
                    );
                    keep_selection_on_right_click(
                        ctx,
                        id,
                        before,
                        &r,
                        ui.input(|i| i.pointer.secondary_pressed()),
                    );
                });
        });

        assert_eq!(
            selected_message_text(&ctx, id, text).as_deref(),
            Some("bcd"),
            "右键按下之后选区仍然必须是 bcd，不能被收成一个光标"
        );
    }
}

#[cfg(test)]
mod message_menu_tests {
    //! 端到端（离屏）：拖选/预置选区 → 右键按下/抬起 → 点菜单「复制选中内容」。
    //! 这里复刻气泡里最小的一段：只读 TextEdit + 右键菜单 + 选区复制。
    use super::*;

    fn frame(
        ctx: &egui::Context,
        raw: egui::RawInput,
        text: &str,
        id: egui::Id,
        item: &mut egui::Rect,
    ) -> egui::FullOutput {
        ctx.run(raw, |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::none())
                .show(ctx, |ui| {
                    let before = if ui.input(|i| i.pointer.secondary_pressed())
                        && ui.memory(|m| m.has_focus(id))
                    {
                        egui::TextEdit::load_state(ctx, id).and_then(|st| st.cursor.char_range())
                    } else {
                        None
                    };
                    let cache = egui::Id::new(("test_sel_copy", id));
                    if ui.input(|i| i.pointer.secondary_pressed()) && ui.memory(|m| m.has_focus(id)) {
                        match selected_message_text(ctx, id, text) {
                            Some(s) if !s.is_empty() => {
                                ctx.data_mut(|d| d.insert_temp(cache, s));
                            }
                            _ => {
                                ctx.data_mut(|d| d.remove::<String>(cache));
                            }
                        }
                    }
                    let mut ro = ReadOnlyText(text);
                    let resp = ui.add(
                        egui::TextEdit::multiline(&mut ro)
                            .id(id)
                            .font(egui::FontId::proportional(14.0))
                            .frame(false)
                            .margin(egui::Margin::same(0.0))
                            .desired_width(400.0)
                            .desired_rows(1),
                    );
                    keep_selection_on_right_click(
                        ctx,
                        id,
                        before,
                        &resp,
                        ui.input(|i| i.pointer.secondary_pressed()),
                    );
                    resp.context_menu(|ui| {
                        let sel: Option<String> = ui.ctx().data(|d| d.get_temp(cache));
                        let has = sel.as_deref().is_some_and(|s| !s.is_empty());
                        let b = ui.add_enabled(has, egui::Button::new("复制选中内容"));
                        *item = b.rect;
                        if b.clicked() {
                            if let Some(s) = sel {
                                ui.ctx().copy_text(s);
                            }
                            ui.ctx().data_mut(|d| d.remove::<String>(cache));
                            ui.close_menu();
                        }
                        if ui.button("复制整条消息").clicked() {
                            ui.ctx().copy_text(text.to_owned());
                            ui.ctx().data_mut(|d| d.remove::<String>(cache));
                            ui.close_menu();
                        }
                    });
                });
        })
    }

    fn screen() -> egui::RawInput {
        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(520.0, 240.0),
        ));
        raw
    }

    fn pointer(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::default(),
        }
    }

    #[test]
    fn right_click_menu_copies_selection() {
        let ctx = egui::Context::default();
        let id = egui::Id::new("hc_menu_e2e");
        let text = "abcdef";
        let mut item = egui::Rect::NOTHING;
        let mut pos = egui::Pos2::ZERO;

        // 第 1 帧：画出控件，拿到它的矩形
        let mut r0 = screen();
        r0.events.push(egui::Event::PointerMoved(egui::pos2(300.0, 40.0)));
        frame(&ctx, r0, text, id, &mut item);
        // 控件矩形从下一帧的指针命中反推不靠谱，这里用固定布局：Panel 无内边距，正文从 (0,0) 开始
        pos = egui::pos2(60.0, 8.0);

        // 预置选区 1..4，并聚焦
        let mut st = egui::TextEdit::load_state(&ctx, id).unwrap_or_default();
        st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(1),
            egui::text::CCursor::new(4),
        )));
        egui::TextEdit::store_state(&ctx, id, st);
        ctx.memory_mut(|m| m.request_focus(id));

        // 第 2 帧：右键按下（TextEdit 会把选区收成光标，修复逻辑放回去）
        let mut r1 = screen();
        r1.events.push(egui::Event::PointerMoved(pos));
        r1.events.push(pointer(pos, egui::PointerButton::Secondary, true));
        frame(&ctx, r1, text, id, &mut item);
        assert_eq!(
            selected_message_text(&ctx, id, text).as_deref(),
            Some("bcd"),
            "右键按下后选区必须还在",
        );

        // 第 3 帧：右键抬起，菜单打开，记下「复制选中内容」按钮的矩形
        let mut r2 = screen();
        r2.events.push(egui::Event::PointerMoved(pos));
        r2.events.push(pointer(pos, egui::PointerButton::Secondary, false));
        frame(&ctx, r2, text, id, &mut item);
        assert!(
            item.width() > 1.0 && item.height() > 1.0,
            "右键后菜单里应该有「复制选中内容」按钮",
        );

        // 第 4-6 帧：把鼠标移到菜单项上并左键点击
        let c = item.center();
        let mut r3 = screen();
        r3.events.push(egui::Event::PointerMoved(c));
        frame(&ctx, r3, text, id, &mut item);

        let mut r4 = screen();
        r4.events.push(egui::Event::PointerMoved(c));
        r4.events.push(pointer(c, egui::PointerButton::Primary, true));
        frame(&ctx, r4, text, id, &mut item);

        let mut r5 = screen();
        r5.events.push(egui::Event::PointerMoved(c));
        r5.events.push(pointer(c, egui::PointerButton::Primary, false));
        let out = frame(&ctx, r5, text, id, &mut item);

        assert_eq!(
            out.platform_output.copied_text, "bcd",
            "点「复制选中内容」应该只复制 bcd，而不是整条消息",
        );
    }
}

#[cfg(test)]
mod frp_url_tests {
    use super::frp_access_url;
    use crate::config::{FrpCfg, FrpTunnel};

    #[test]
    fn tcp_uses_server_and_remote_port() {
        let f = FrpCfg {
            server_addr: "frp.example.com".into(),
            ..Default::default()
        };
        let t = FrpTunnel {
            proxy_type: "tcp".into(),
            remote_port: 6000,
            ..Default::default()
        };
        assert_eq!(
            frp_access_url(&f, &t, 48620).as_deref(),
            Some("https://frp.example.com:6000")
        );
    }

    #[test]
    fn domain_modes_use_custom_domain_or_subdomain() {
        let f = FrpCfg {
            server_addr: "frp.example.com".into(),
            ..Default::default()
        };
        let mut t = FrpTunnel {
            proxy_type: "https".into(),
            custom_domain: "home.example.com".into(),
            ..Default::default()
        };
        assert_eq!(
            frp_access_url(&f, &t, 48620).as_deref(),
            Some("https://home.example.com")
        );
        t.custom_domain.clear();
        t.subdomain = "home".into();
        assert_eq!(
            frp_access_url(&f, &t, 48620).as_deref(),
            Some("https://home.frp.example.com")
        );
    }

    #[test]
    fn non_file_tcp_tunnel_is_not_shown_as_https() {
        let f = FrpCfg {
            server_addr: "frp.example.com".into(),
            ..Default::default()
        };
        let t = FrpTunnel {
            proxy_type: "tcp".into(),
            local_port: 25565,
            remote_port: 25565,
            ..Default::default()
        };
        assert_eq!(
            frp_access_url(&f, &t, 48620).as_deref(),
            Some("frp.example.com:25565"),
            "游戏/远程服务的协议由服务自己决定，不能冒充 HTTPS 入口"
        );
    }

    #[test]
    fn missing_required_fields_return_none() {
        let f = FrpCfg {
            server_addr: "".into(),
            ..Default::default()
        };
        let mut t = FrpTunnel {
            proxy_type: "tcp".into(),
            remote_port: 0,
            ..Default::default()
        };
        assert_eq!(frp_access_url(&f, &t, 48620), None);
        t.remote_port = 6000;
        assert_eq!(frp_access_url(&f, &t, 48620), None);
    }
}

#[cfg(test)]
mod ddns_text_tests {
    //! 用户反馈：DDNS 卡片显示「39370 秒以前 / 强制刷新剩余 0 / 成功 0 失败 0」。
    //! 一半是时间没转成人话，一半是没在跑的时候还在展示旧数据。
    use super::*;

    #[test]
    fn fmt_secs_is_human_readable() {
        assert_eq!(fmt_secs(0), "0 秒");
        assert_eq!(fmt_secs(59), "59 秒");
        assert_eq!(fmt_secs(90), "1 分钟");
        assert_eq!(fmt_secs(3599), "59 分钟");
        assert_eq!(fmt_secs(39370), "10 小时", "不能再出现「39370 秒」这种看不懂的数字");
        assert_eq!(fmt_secs(86_400 * 2 + 5), "2 天");
    }

    #[test]
    fn inactive_ddns_explains_why() {
        let mut s = crate::tunnel::TunnelStatus {
            enabled: false,
            ..Default::default()
        };
        assert!(ddns_off_reason(&s).contains("总开关"), "总开关关着要说清楚");
        s.enabled = true;
        assert!(ddns_off_reason(&s).contains("DDNS"), "未生效原因要指向 DDNS 开关");
    }
}

#[cfg(test)]
mod cert_page_render_tests {
    //! 证书页 / frp 卡片是本版本改动最大的两块 UI：
    //! 这里按生产宽度整页画一遍，保证新增的「两条证书」「每条连接一张证书」
    //! 这些区块不会因为布局（Grid/宽度/闭包里的按钮）直接 panic。
    use super::*;
    use std::sync::Arc;

    fn build() -> (Arc<AppState>, Ui, std::path::PathBuf) {
        let base = std::env::temp_dir().join(format!("httpcore-ui-cert-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let mut cfg = config::Config::default();
        cfg.share_root = base.join("share").to_string_lossy().to_string();
        std::fs::create_dir_all(&cfg.share_root).unwrap();
        cfg.tunnel.frp.server_addr = "frp.example.com".into();
        cfg.tunnel.frp.token = "secret-token".into();
        cfg.tunnel.frp.user = "alice".into();
        let mut web = config::FrpTunnel::default();
        web.name = "web".into();
        web.service_name = "网页服务".into();
        web.local_port = 8080;
        web.proxy_type = "https".into();
        web.custom_domain = "home.example.com".into();
        cfg.tunnel.frp.tunnels.push(web);
        let st = Arc::new(AppState::open(cfg, &base.join("t.db")).unwrap());
        let app = Ui::new(st.clone(), false);
        (st, app, base)
    }

    #[test]
    fn frp_cards_and_cert_page_render_at_production_width() {
        let (st, mut app, base) = build();
        for (w, h) in [(980.0f32, 700.0f32), (1180.0, 900.0)] {
            let ctx = egui::Context::default();
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(w, h),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::none())
                        .show(ctx, |ui| {
                            let cfg = st.cfg();
                            let status = st.tunnel().status();
                            ui.vertical(|ui| {
                                app.tunnel_frp(ui, &cfg, &status);
                                app.tunnel_cert(ui);
                                app.tun_page = TunPage::Frp;
                            });
                        });
                },
            );
        }
        // 再画一遍「导入证书」展开态（文件模式 + 粘贴模式），这两块文本框也要能正常布局。
        app.frp_cert_target = "test-id".into();
        for paste in [false, true] {
            app.frp_cert_paste = paste;
            let ctx = egui::Context::default();
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1180.0, 900.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::none())
                        .show(ctx, |ui| {
                            app.tunnel_cert(ui);
                        });
                },
            );
        }
        // 测试进程里别真的留一个托盘图标
        if let Some(t) = app.tray.as_ref() {
            crate::tray::hide(t);
        }
        let _ = std::fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod nginx_page_render_tests {
    //! Nginx 反代（测试）页 / frp 占位页 / DDNS 页按生产宽度整页画一遍，
    //! 保证新增的规则卡片、警告条和占位文案不会因为布局直接 panic。
    use super::*;
    use std::sync::Arc;

    fn build() -> (Arc<AppState>, Ui, std::path::PathBuf) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::temp_dir().join(format!(
            "httpcore-ui-nginx-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let mut cfg = config::Config::default();
        cfg.share_root = base.join("share").to_string_lossy().to_string();
        std::fs::create_dir_all(&cfg.share_root).unwrap();
        cfg.tunnel.direct.ddns.enabled = true;
        cfg.tunnel.direct.ddns.provider = "dynv6".into();
        cfg.tunnel.direct.ddns.domain = "home.example.com".into();
        cfg.nginx.enabled = true;
        cfg.nginx.port = 443;
        cfg.nginx.rules = vec![
            config::NginxRule {
                enabled: true,
                name: "API".into(),
                path: "/api".into(),
                target_host: "127.0.0.1".into(),
                target_port: 8080,
                strip_prefix: false,
            },
            config::NginxRule {
                enabled: false,
                name: "旧服务".into(),
                path: "/old".into(),
                target_host: "127.0.0.1".into(),
                target_port: 48620, // 故意指向文件服务端口，界面要能提示
                strip_prefix: true,
            },
        ];
        let st = Arc::new(AppState::open(cfg, &base.join("t.db")).unwrap());
        let app = Ui::new(st.clone(), false);
        (st, app, base)
    }

    #[test]
    fn guide_windows_render_for_ipv6_frp_and_nginx() {
        let (st, mut app, base) = build();
        for kind in [GuideKind::Ipv6, GuideKind::Frp, GuideKind::Nginx] {
            app.guide = Some(kind);
            let ctx = egui::Context::default();
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1180.0, 780.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::none())
                        .show(ctx, |ui| {
                            let cfg = st.cfg();
                            let status = st.tunnel().status();
                            app.tunnel_direct(ui, &cfg, &status);
                        });
                    app.guide_window(ctx);
                },
            );
        }
        if let Some(t) = app.tray.as_ref() {
            crate::tray::hide(t);
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn logs_feedback_and_about_render_with_new_copy() {
        let (st, mut app, base) = build();
        let ctx = egui::Context::default();
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(980.0, 700.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::none())
                    .show(ctx, |ui| {
                        ui.vertical(|ui| {
                            app.settings_logs(ui);
                            app.settings_about(ui);
                        });
                    });
            },
        );
        if let Some(t) = app.tray.as_ref() {
            crate::tray::hide(t);
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn nginx_apply_ui_message_settles_to_result_instead_of_staying_in_progress() {
        let mut st = crate::nginx::NginxStatus::default();
        st.rev = 2;
        st.message = "Nginx 已启动，正在监听 https://home.example.com:443".into();
        let mut pending = true;
        let mut msg = Some((true, "已保存，正在应用配置…".into()));
        settle_nginx_apply_ui(&mut pending, 1, crate::state::now_ms(), &st, &mut msg);
        assert!(!pending);
        assert_eq!(
            msg,
            Some((true, st.message.clone())),
            "后台线程完成后提示必须换成最终成功结果"
        );

        let mut st = crate::nginx::NginxStatus::default();
        st.rev = 3;
        st.error = "nginx 启动失败".into();
        let mut pending = true;
        let mut msg = Some((true, "正在重新应用 Nginx 配置…".into()));
        settle_nginx_apply_ui(&mut pending, 2, crate::state::now_ms(), &st, &mut msg);
        assert!(!pending);
        assert_eq!(msg, Some((false, "应用失败：nginx 启动失败".into())));

        let mut pending = true;
        let mut msg = Some((true, "已保存，正在应用配置…".into()));
        let stale = crate::nginx::NginxStatus::default();
        settle_nginx_apply_ui(&mut pending, 0, crate::state::now_ms() - 31_000, &stale, &mut msg);
        assert!(!pending, "超过 30 秒不能一直卡在正在应用");
        assert!(matches!(msg, Some((false, ref m)) if m.contains("耗时较长")));
    }

    #[test]
    fn nginx_ddns_and_frp_placeholder_render_at_production_width() {
        let (st, mut app, base) = build();
        for (w, h) in [(980.0f32, 700.0f32), (1180.0, 900.0)] {
            let ctx = egui::Context::default();
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(w, h),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::none())
                        .show(ctx, |ui| {
                            let cfg = st.cfg();
                            let status = st.tunnel().status();
                            ui.vertical(|ui| {
                                app.svc_nginx(ui, &cfg);
                                app.tunnel_frp(ui, &cfg, &status);
                                app.tunnel_overview(ui, &cfg, &status);
                                app.svc_overview(ui, &cfg);
                            });
                        });
                },
            );
        }
        if let Some(t) = app.tray.as_ref() {
            crate::tray::hide(t);
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 穿透总览：总开关只在最上面出现一次，下方 IPv6 DDNS / frp 两张通道卡片
    /// 在宽屏并排、窄屏上下排，两条分支都要能正常渲染。
    #[test]
    fn overview_columns_only_on_wide_screens_and_long_pills_are_shortened() {
        assert!(!overview_two_columns(724.0), "主窗口最小宽度下的内容区不能并排");
        assert!(!overview_two_columns(924.0), "默认 1180 窗口（扣掉侧栏和边距）也不能并排");
        assert!(overview_two_columns(OVERVIEW_TWO_COLUMN_MIN_WIDTH));
        let long = "very-long-hostname-for-overlap-test.example.com";
        let short = shorten_pill_text(long, 34);
        assert!(short.chars().count() <= 34);
        assert!(short.contains('…'));
        assert_eq!(shorten_pill_text("short.example.com", 34), "short.example.com");
    }

    #[test]
    fn tunnel_overview_cards_never_overlap_with_long_domain_or_frp_addr() {
        let (st, mut app, base) = build();
        let mut cfg = st.cfg();
        cfg.tunnel.enabled = true;
        cfg.tunnel.direct.ddns.enabled = true;
        cfg.tunnel.direct.ddns.domain = format!("{}.example.com", "a".repeat(70));
        cfg.tunnel.frp.server_addr = format!("{}.example.com", "b".repeat(70));
        cfg.tunnel.frp.server_addr = cfg.tunnel.frp.server_addr.chars().take(80).collect();
        st.set_cfg(cfg.clone());
        app.tun = cfg.tunnel.clone();
        for width in [724.0f32, 924.0, 1300.0] {
            let ctx = egui::Context::default();
            let out = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 900.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::none())
                        .show(ctx, |ui| {
                            let cfg = st.cfg();
                            let status = st.tunnel().status();
                            app.tunnel_overview(ui, &cfg, &status);
                        });
                },
            );
            fn collect_card_rects(shape: &egui::Shape, out: &mut Vec<egui::Rect>) {
                match shape {
                    egui::Shape::Rect(r)
                        if r.fill == CARD && r.rect.width() > 250.0 && r.rect.height() > 70.0 =>
                    {
                        out.push(r.rect);
                    }
                    egui::Shape::Vec(v) => {
                        for s in v {
                            collect_card_rects(s, out);
                        }
                    }
                    _ => {}
                }
            }
            let mut cards = Vec::new();
            for cs in &out.shapes {
                collect_card_rects(&cs.shape, &mut cards);
            }
            assert!(cards.len() >= 3, "至少应有总览卡 + 两张通道卡，实际 {cards:?}");
            for i in 0..cards.len() {
                assert!(
                    cards[i].width() <= width + 0.5,
                    "宽度 {width} 时卡片超出内容区：{cards:?}"
                );
                for j in (i + 1)..cards.len() {
                    assert!(
                        !cards[i].intersects(cards[j]),
                        "宽度 {width} 时卡片重叠：{:?} 与 {:?}",
                        cards[i],
                        cards[j]
                    );
                }
            }
        }
        if let Some(t) = app.tray.as_ref() {
            crate::tray::hide(t);
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn tunnel_overview_renders_wide_and_narrow_layouts() {
        let (st, mut app, base) = build();
        for (w, h) in [
            (640.0f32, 900.0f32),
            (900.0, 900.0),
            (1180.0, 900.0),
        ] {
            let ctx = egui::Context::default();
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(w, h),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::none())
                        .show(ctx, |ui| {
                            let cfg = st.cfg();
                            let status = st.tunnel().status();
                            app.tunnel_overview(ui, &cfg, &status);
                        });
                },
            );
        }
        if let Some(t) = app.tray.as_ref() {
            crate::tray::hide(t);
        }
        let _ = std::fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod frp_form_layout_tests {
    //! 用户反馈：手机配对卡片的「隐藏」按钮和说明文字重叠。
    //! 这里直接把那一行按生产宽度画出来，断言两个矩形不相交。
    use super::*;

    /// 生产代码里真正会出现的两种文案（展开 / 隐藏状态）。
    const HINTS: [&str; 2] = ["6 位字母+数字码，电脑端确认", "配对码已隐藏，点「显示」查看"];

    fn render_row(text: &str, width: f32) -> (egui::Rect, egui::Rect) {
        let ctx = egui::Context::default();
        let mut rects = (egui::Rect::NOTHING, egui::Rect::NOTHING);
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 240.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::none())
                    .show(ctx, |ui| {
                        let (text, btn, _) = hint_with_toggle(ui, text, "隐藏", ACCENT);
                        rects = (text, btn);
                    });
            },
        );
        rects
    }

    #[test]
    fn pair_hint_and_button_never_overlap() {
        // 左栏生产宽度是 300–360px，另外把更窄的极端值也测了。
        for hint in HINTS {
            for width in [230.0f32, 250.0, 260.0, 300.0, 360.0, 420.0] {
                let (text, btn) = render_row(hint, width);
                assert!(
                    text.width() > 0.0 && btn.width() > 0.0,
                    "「{hint}」宽度 {width} 时控件没画出来：text={text:?} btn={btn:?}"
                );
                assert!(
                    !text.intersects(btn),
                    "「{hint}」宽度 {width} 时「隐藏」按钮压到说明文字：text={text:?} btn={btn:?}"
                );
                assert!(
                    text.right() <= btn.left() + 0.5,
                    "「{hint}」宽度 {width} 时文字越过按钮左边：{} > {}",
                    text.right(),
                    btn.left()
                );
            }
        }
    }

    #[test]
    fn pair_hint_stays_single_line_in_production_width() {
        // 左栏 300–360px，卡片左右各 20px 内边距 → 真正可用宽度 260–320px。
        // 上个版本为了防重叠让文字换行，结果把卡片撑高了；这里必须一行放得下。
        for hint in HINTS {
            for width in [260.0f32, 280.0, 300.0, 320.0] {
                let (text, _) = render_row(hint, width);
                assert!(
                    text.height() <= 18.0,
                    "「{hint}」在宽度 {width} 时换行了（高 {}），卡片会被拉长",
                    text.height()
                );
            }
        }
    }

    /// 用户反馈：概览「手机配对」卡片高 847px，配对码在 y=762、二维码直接掉到窗口外。
    /// 根因是这一行用 `ui.with_layout` 直接吃满了父级的剩余高度（竖直布局里 = 整列）。
    /// 这个测试在 600px 高的竖直容器里画这一行：它只能占一行，后面的内容必须紧跟。
    #[test]
    fn pair_hint_row_does_not_eat_column_height() {
        let ctx = egui::Context::default();
        let mut text_y = 0.0f32;
        let mut next_y = 0.0f32;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(360.0, 600.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::none())
                    .show(ctx, |ui| {
                        ui.vertical(|ui| {
                            let (text, _, _) = hint_with_toggle(ui, HINTS[0], "隐藏", ACCENT);
                            text_y = text.center().y;
                            next_y = ui.label("下一行").rect.center().y;
                        });
                    });
            },
        );
        assert!(
            text_y < 40.0,
            "说明行被推到 y={text_y}：这一行吃掉了整列高度，卡片会被撑高"
        );
        assert!(
            next_y - text_y < 40.0,
            "后续内容被甩到 y={next_y}（说明行在 {text_y}）：这一行占了不止一行"
        );
    }
}

#[cfg(test)]
mod terms_window_layout_tests {
    use super::*;

    #[test]
    fn terms_window_is_not_fullscreen() {
        for (w, h) in [(980.0f32, 640.0f32), (1180.0, 780.0), (1920.0, 1080.0)] {
            let (ww, wh) = terms_window_size(w, h);
            assert!(ww < w - 80.0, "条款窗口宽度 {ww} 贴近/超过主窗口宽度 {w}");
            assert!(wh < h - 80.0, "条款窗口高度 {wh} 贴近/超过主窗口高度 {h}");
        }
    }
}
