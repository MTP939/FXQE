//! 群规则：自然语言（多语言关键词 + 数字）→ 可执行的结构化规则 + 自定义规则。
//!
//! 设计目标：
//! - 群主/管理员写一句人话（中文、英文、俄文、日文、韩文、西班牙文、法文、德文、葡萄牙文、
//!   意大利文、阿拉伯文、印地文、越南文、土耳其文、印尼文等常见关键词 + 数字 + 表情符号），
//!   本模块在本地把它解释为统一规则，不需要联网、不调用外部 AI、不依赖具体语言。
//! - 同时支持 `key=value` 自定义规则，供希望精确控制的用户使用。
//! - 解释结果确定且可重复：规则原文随群元数据签名分发，每个成员本地用同一套解释器编译并执行。
//! - 解释不了的自定义行不会丢，作为「自定义规则（展示，不自动拦截）」原样展示给成员。

use serde::{Deserialize, Serialize};

/// 群规则原文（随 GroupMeta 签名分发）
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct GroupRules {
    /// 自然语言规则，一行一条或整段均可
    #[serde(default)]
    pub text: String,
    /// 自定义精确规则，一行一条，如 `max_length=200`、`flood=5/10`
    #[serde(default)]
    pub custom: Vec<String>,
}

/// 自然语言 + 自定义规则解释后的可执行规则
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct CompiledRules {
    pub max_length: Option<usize>,
    pub flood_limit: Option<u32>,
    pub flood_window: u32,
    pub no_links: bool,
    pub no_ads: bool,
    pub no_images: bool,
    pub no_video: bool,
    pub no_audio: bool,
    pub no_files: bool,
    pub no_profanity: bool,
    pub no_caps: bool,
    pub max_mentions: Option<usize>,
    /// 禁止 @全体成员 / @所有人
    #[serde(default)]
    pub no_everyone: bool,
    pub quiet_start: Option<u32>,
    pub quiet_end: Option<u32>,
    pub banned_words: Vec<String>,
    pub require_prefix: Option<String>,
    /// 无法自动执行、只展示的自定义规则
    #[serde(default)]
    pub notes: Vec<String>,
}

impl CompiledRules {
    pub fn is_empty(&self) -> bool {
        self.max_length.is_none()
            && self.flood_limit.is_none()
            && !self.no_links
            && !self.no_ads
            && !self.no_images
            && !self.no_video
            && !self.no_audio
            && !self.no_files
            && !self.no_profanity
            && !self.no_caps
            && self.max_mentions.is_none()
            && !self.no_everyone
            && self.quiet_start.is_none()
            && self.banned_words.is_empty()
            && self.require_prefix.is_none()
    }

    /// 给界面看的一句话中文摘要
    pub fn summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(n) = self.max_length { parts.push(format!("最多 {n} 字")); }
        if let Some(n) = self.flood_limit {
            parts.push(format!("{}最多 {n} 条", flood_win_label(self.flood_window)));
        }
        if self.no_links { parts.push("禁止链接".into()); }
        if self.no_ads { parts.push("禁止广告".into()); }
        if self.no_images { parts.push("禁止图片".into()); }
        if self.no_video { parts.push("禁止视频".into()); }
        if self.no_audio { parts.push("禁止语音".into()); }
        if self.no_files { parts.push("禁止文件".into()); }
        if self.no_profanity { parts.push("禁止脏话".into()); }
        if self.no_caps { parts.push("禁止全大写".into()); }
        if let Some(n) = self.max_mentions { parts.push(format!("最多 @{n} 人")); }
        if self.no_everyone { parts.push("禁止@全体成员".into()); }
        if let (Some(a), Some(b)) = (self.quiet_start, self.quiet_end) {
            parts.push(format!("{}–{} 静音", fmt_hhmm(a), fmt_hhmm(b)));
        }
        if !self.banned_words.is_empty() {
            parts.push(format!("禁词：{}", self.banned_words.join("、")));
        }
        if let Some(p) = &self.require_prefix { parts.push(format!("必须以「{p}」开头")); }
        if parts.is_empty() { "未识别到会自动拦截的规则".into() } else { parts.join(" · ") }
    }
}

pub fn fmt_hhmm(min: u32) -> String {
    format!("{:02}:{:02}", (min / 60) % 24, min % 60)
}

fn flood_win_label(w: u32) -> String {
    let w = w.max(1);
    if w % 86400 == 0 { if w == 86400 { "每天".into() } else { format!("每 {} 天", w / 86400) } }
    else if w % 3600 == 0 { if w == 3600 { "每小时".into() } else { format!("每 {} 小时", w / 3600) } }
    else if w % 60 == 0 { if w == 60 { "每分钟".into() } else { format!("每 {} 分钟", w / 60) } }
    else { format!("{w} 秒内") }
}

// ---------------------------------------------------------------------------
// 多语言关键词表
// ---------------------------------------------------------------------------
fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x9FFF | 0x3040..=0x30FF | 0xAC00..=0xD7AF | 0x20000..=0x2FA1F)
}

/// 关键词匹配：短英文词按词边界匹配（no 不命中 nobody / note），其他语言子串匹配
fn has_token(s: &str, tok: &str) -> bool {
    let tok = tok.trim();
    if tok.is_empty() { return false; }
    let short_ascii = tok.len() <= 4 && tok.is_ascii() && tok.chars().all(|c| c.is_ascii_alphabetic());
    if !short_ascii { return s.contains(tok); }
    let mut from = 0usize;
    while let Some(pos) = s[from..].find(tok) {
        let i = from + pos;
        let j = i + tok.len();
        let before_ok = s[..i].chars().next_back().map(|c| !c.is_alphanumeric()).unwrap_or(true);
        let after_ok = s[j..].chars().next().map(|c| !c.is_alphanumeric()).unwrap_or(true);
        if before_ok && after_ok { return true; }
        from = j;
    }
    false
}

fn has_any(s: &str, words: &[&str]) -> bool {
    words.iter().any(|w| has_token(s, w))
}

const DENY: &[&str] = &[
    "禁止", "不要", "不许", "不准", "不能", "不可", "不可以", "不行", "严禁", "不得", "勿", "别发", "别在", "别再",
    "别乱", "别用", "别带", "别说", "别聊", "别刷", "别打", "千万别", "不允许", "不支持", "不接受", "不欢迎", "杜绝",
    "抵制", "拒绝", "反对", "谢绝", "避免", "零容忍", "一律禁止", "严禁任何", "禁发", "禁用",
    "no", "not", "don't", "dont", "do not", "never", "ban", "banned", "forbid", "forbidden", "disallow",
    "prohibit", "prohibited", "avoid", "without", "stop", "block", "reject", "not allowed", "refrain", "no way",
    "нельзя", "запрещ", "не", "без",
    "ダメ", "だめ", "しないで", "いけない", "止めて", "마세요", "말라", "말아", "하지 마", "하지마", "안 돼", "금지",
    "prohibido", "no se permite", "no permitido", "evitar", "interdit", "ne pas", "pas de", "veuillez ne pas",
    "verboten", "nicht", "kein", "keine", "unterlassen", "proibido", "não", "nao", "evitar", "vietat", "non",
    "ممنوع", "لا", "निषेध", "मना", "मत", "cấm", "không", "đừng", "yasak", "dilarang", "jangan", "göndermeyin",
    "paylaşmayın", "yapmayın", "mayın", "meyin",
];

const LENGTH: &[&str] = &[
    "字数", "长度", "最多", "不超过", "别超过", "不得超过", "以内", "以下", "超过", "少于", "小于", "不多于", "至多",
    "最长", "以上限", "上限", "字数限制", "字数上限", "个字", "字以内", "字以下", "太短", "太长",
    "length", "chars", "characters", "max char", "maximum char", "limit", "longer than", "under", "within", "at most", "no more than", "up to", "too long", "keep it short", "brief", "concise",
    "символ", "длин", "знаков", "сколько символов",
    "文字数", "文字", "長さ", "文字以内", "글자", "글자수", "길이", "이내",
    "caracteres", "longitud", "máximo", "maximo", "caractères", "caracteres", "longueur",
    "zeichen", "länge", "lange", "caratteri", "lunghezza", "caract", "comprimento",
    "حرف", "طول", "अक्षर", "लंबाई", "ký tự", "độ dài", "karakter", "uzunluk", "panjang",
];

const FLOOD: &[&str] = &[
    "刷屏", "刷消息", "灌水", "水群", "轰炸", "连续发", "频繁", "频率", "每分钟", "每小时", "每秒", "连发", "狂发",
    "重复", "复读", "相同内容", "消息太多", "发太多", "说太多", "太频繁", "刷广告", "刷图",
    "flood", "spam", "repeat", "too many", "messages per", "message limit", "per minute", "per second", "rate limit", "spamming",
    "флуд", "спам", "много сообщен", "сообщен", "連投", "スパム", "連続", "メッセージ",
    "도배", "스팸", "연속", "메시지", "flood", "spam", "mensajes", "repetir", "spam", "messages", "inonder",
    "flut", "nachrichten", "flood", "mensagens", "spam", "messaggi", "سبام", "إزعاج", "رسائل",
    "स्पैम", "फ्लड", "संदेश", "spam", "tin nhắn", "flood", "mesaj", "spam", "pesan", "berulang",
];

const LINKS: &[&str] = &[
    "链接", "网址", "外链", "url", "http", "https", "超链接", "网站", "二维码",
    "link", "links", "url", "urls", "website", "websites", "hyperlink",
    "ссылк", "ссыл", "сайт", "url", "リンク", "URL", "サイト",
    "링크", "url", "사이트", "enlace", "enlaces", "link", "vinculo", "lien", "liens", "site",
    "link", "links", "seite", "link", "links", "sítio", "link", "links", "site",
    "collegamento", "link", "رابط", "روابط", "موقع", "लिंक", "लिंक", "साइट",
    "liên kết", "đường dẫn", "trang web", "bağlantı", "link", "site", "tautan", "link", "situs", "🔗",
];

const ADS: &[&str] = &[
    "广告", "推广", "引流", "微商", "代购", "加微信", "加v", "加 V", "vx", "优惠", "促销", "带货",
    "卖东西", "推销", "返利", "兼职", "刷单", "低价", "团购", "拼团", "二维码", "拉人", "拉群", "拉新", "私加", "加好友",
    "转发抽奖", "博彩", "彩票", "兼职日赚", "返现", "扫码",
    "ad", "ads", "advert", "advertising", "promo", "promotion", "marketing", "selling", "sale",
    "discount", "shop", "sponsor", "affiliate",
    "реклам", "продаж", "магазин", "скидк", "広告", "宣伝", "販売", "セール", "광고", "판매", "홍보",
    "anuncio", "publicidad", "promoción", "venta", "descuento", "publicité", "promo", "vente", "annonce",
    "werbung", "anzeige", "verkauf", "rabatt", "propaganda", "venda", "desconto", "pubblicità", "vendita",
    "sconto", "إعلان", "دعاية", "بيع", "विज्ञापन", "बिक्री", "promo", "quảng cáo", "bán hàng",
    "reklam", "satış", "indirim", "iklan", "jualan", "diskon", "📢", "💰", "🛒",
];

const MEDIA_IMAGE: &[&str] = &[
    "图片", "照片", "发图", "传图", "贴图", "表情", "表情包", "截图", "头像", "相册",
    "image", "images", "photo", "photos", "picture", "pictures", "pic", "pics", "sticker", "sticker", "memes", "gif",
    "картин", "фото", "изображен", "смайл", "画像", "写真", "画像", "이미지", "사진", "그림", "스티커",
    "imagen", "imágenes", "foto", "fotos", "figurinha", "image", "images", "photo", "bild", "bilder", "foto",
    "imagem", "immagine", "foto", "صورة", "صور", "ملصق", "तस्वीर", "छवि", "ảnh", "hình ảnh", "resim", "foto", "gambar", "🖼", "📷",
];

const MEDIA_VIDEO: &[&str] = &[
    "视频", "影片", "录像", "电影", "小视频", "直播",
    "video", "videos", "movie", "movies", "clip", "clips", "live stream", "stream",
    "видео", "ролик", "動画", "映像", "ビデオ", "영상", "비디오", "동영상",
    "vídeo", "video", "film", "película", "vidéo", "film", "video", "vídeo", "video", "filme",
    "فيديو", "مقطع", "वीडियो", "फिल्म", "video", "phim", "video", "klip", "вазн?",
    "🎬", "📹",
];

const MEDIA_AUDIO: &[&str] = &[
    "语音", "音频", "录音", "声音", "语音条", "听筒",
    "audio", "voice", "voice note", "voice message", "sound", "record", "recording",
    "аудио", "голос", "звук", "音声", "ボイス", "録音", "음성", "오디오", "보이스", "녹음",
    "audio", "voz", "nota de voz", "áudio", "son", "audio", "voix", "ton", "audio", "stimme", "áudio", "voz",
    "audio", "voce", "suono", "صوت", "تسجيل", "ऑडियो", "आवाज़", "âm thanh", "ghi âm", "ses", "sesli", "suara", "audio", "🎤", "🔊",
];

const MEDIA_FILE: &[&str] = &[
    "文件", "附件", "文档", "压缩包", "安装包", "apk", "exe", "压缩文件", "链接文件",
    "file", "files", "attachment", "attachments", "document", "documents", "archive", "zip", "rar", "apk", "exe",
    "файл", "файлы", "документ", "архив", "файл", "ファイル", "添付", "文書", "압축", "파일", "첨부", "문서",
    "archivo", "archivos", "adjunto", "documento", "fichier", "fichiers", "pièce jointe", "document",
    "datei", "dateien", "anhang", "dokument", "arquivo", "arquivos", "anexo", "documento",
    "file", "allegato", "documento", "ملف", "ملفات", "مرفق", "फ़ाइल", "फाइल", "अटैचमेंट", "tệp", "tài liệu", "đính kèm",
    "dosya", "ek", "belge", "berkas", "lampiran", "dokumen", "📎", "📁", "🗂",
];

const PROFANITY: &[&str] = &[
    "脏话", "辱骂", "骂人", "人身攻击", "侮辱", "文明用语", "文明", "礼貌", "尊重", "友善", "友好", "和谐", "素质", "粗口", "爆粗", "喷人", "别骂", "禁止骂",
    "friendly", "polite", "civil", "be nice", "respect", "kind",
    "profanity", "swear", "swearing", "insult", "insults", "abusive", "rude", "curse", "cursing",
    "bad words", "no bad language", "respectful", "no insult", "harassment",
    "мат", "ругат", "ругател", "оскорбл", "хамств", "нецензур", "暴言", "侮辱", "罵倒", "悪口", "욕설", "비방", "욕",
    "insulto", "grosería", "groseria", "lenguaje soez", "insulte", "grossièreté", "vulgaire",
    "beleidigung", "schimpfwort", "fluch", "ofensa", "palavrão", "palavrao", "insulto", "parolaccia", "offesa",
    "شتائم", "إهانة", "गाली", "अपशब्द", "भद्दी", "chửi", "tục", "xúc phạm", "küfür", "hakaret", "kasar", "makian", "😡",
];

const CAPS: &[&str] = &[
    "全大写", "大写字母", "大写刷屏", "全部大写", "别全大写", "不要大写",
    "caps", "all caps", "uppercase", "capital letters", "shouting", "shout", "caps lock",
    "капс", "заглавн", "大文字", "全部大文字", "대문자", "전부 대문자",
    "mayúsculas", "mayusculas", "majuscules", "majuscules", "großbuchstaben", "grossbuchstaben", "versalien",
    "maiúsculas", "maiusculas", "maiuscole", "أحرف كبيرة", "बड़े अक्षर", "chữ hoa", "büyük harf", "huruf besar", "🔠",
];

const MENTIONS: &[&str] = &[
    "@", "艾特", "提及", "提到", "叫人", "点人", "at 人", "at人", "at所有人", "at全体", "全体成员", "所有人",
    "mention", "mentions", "at people", "tag", "tags", "tagging", "everyone", "all",
    "упомин", "отмет", "ө?",
    "メンション", "お知らせ", "呼び出し", "멘션", "호출",
    "mención", "mencion", "etiquetar", "mention", "identifications", "erwähnung", "markieren",
    "menção", "mencao", "menzione", "ذكر", "إشارة", "उल्लेख", "मेंशन", "đề cập", "nhắc", "bahsetme", "etiketleme", "sebutan", "tag",
];

const QUIET: &[&str] = &[
    "夜间", "晚上", "半夜", "凌晨", "清晨", "睡眠时间", "睡觉时间", "静音", "禁言时段", "宵禁", "休息时间", "免打扰", "晚点", "深夜",
    "安静", "别吵", "勿扰", "睡觉", "打烊", "关门", "安静时段", "睡觉时段", "晚上别",
    "quiet hours", "quiet hour", "night", "nighttime", "sleep", "do not disturb", "dnd", "mute", "silent", "curfew", "after hours", "bedtime",
    "тихие часы", "ночью", "ночное время", "не беспокоить", "с тишина", "ночь",
    "夜間", "深夜", "おやすみ", "通知しない", "静かに", "야간", "밤", "수면", "방해 금지", "조용한",
    "horas de silencio", "no molestar", "noche", "heures silencieuses", "ne pas déranger", "nuit",
    "ruhezeiten", "nicht stören", "nacht", "horário de silêncio", "não perturbe", "noite",
    "ore silenziose", "non disturbare", "notte", "ساعات الهدوء", "عدم الإزعاج", "ليل",
    " quiet hours", "रात", "परेशान न करें", "giờ yên tĩnh", "đừng làm phiền", "ban đêm",
    "sessiz saatler", "rahatsız etmeyin", "gece", "jam tenang", "jangan ganggu", "malam", "🌙", "😴", "🤫", "🔇",
];

const BAN_WORDS: &[&str] = &[
    "禁词", "敏感词", "违禁词", "禁止说", "不能说", "不许说", "不准说", "屏蔽词", "过滤词", "禁用词", "敏感内容", "违禁内容",
    "禁止出现", "不许出现", "不能出现", "不要出现", "不许提", "不能提", "不要提", "禁止提",
    "banned words", "banned word", "forbidden words", "forbidden word", "blocked words", "blocked word", "blacklist words", "bad words", "prohibited words", "do not say", "can't say", "cannot say",
    "запрещенные слова", "запрещённые слова", "стоп-слова", "нельзя говорить", "мат", "禁句", "禁止ワード", "言ってはいけない", "금지어", "금칙어", "하지마",
    "palabras prohibidas", "palabras bloqueadas", "no decir", "mots interdits", "mots interdits", "interdire", "verbotene wörter", "gesperrte wörter", "nicht sagen",
    "palavras proibidas", "não dizer", "parole vietate", "non dire", "كلمات ممنوعة", "ممنوع", "प्रतिबंधित शब्द", "मना शब्द", "từ cấm", "không được nói", "yasak kelimeler", "kata terlarang", "jangan katakan",
];

const PREFIX: &[&str] = &[
    "开头", "前缀", "必须以", "开头必须", "格式", "前缀必须", "每句以", "每条以", "开头加", "开头带", "每句开头",
    "start each", "begin each", "must include",
    "prefix", "start with", "starts with", "begin with", "begins with", "must start", "must begin",
    "префикс", "начина", "必須", "から始", "プレフィックス", "시작", "접두",
    "prefijo", "empezar", "comenzar", "préfixe", "commencer", "präfix", "beginnen", "prefixo", "começar",
    "prefisso", "iniziare", "بادئة", "يبدأ", "उपसर्ग", "से शुरू", "tiền tố", "bắt đầu", "önek", "başla", "awalan", "mulai",
];

const PROFANITY_WORDS: &[&str] = &[
    "傻逼", "傻b", "傻比", "煞笔", "傻屌", "操你", "草泥马", "草尼马", "他妈的", "妈的", "去死", "滚蛋", "脑残", "贱人", "婊子", "狗东西",
    "fuck", "fucking", "fucker", "shit", "bitch", "asshole", "bastard", "dick", "cunt", "motherfucker", "idiot", "stupid", "retard",
    "блядь", "сука", "хуй", "пизда", "ебать", "мудак", "дурак", "хамло",
    "バカ", "ばか", "アホ", "死ね", "クソ", "바보", "멍청이", "병신", "씨발", "개새끼", "idiota", "imbécil", "imbecil", "mierda", "puta", "joder",
    "merde", "putain", "connard", "idiot", "arschloch", "scheiße", "scheisse", "verdammt", "idiota", "merda", "caralho", "porra",
    "coglione", "stronzo", "idiota", "خر", "حقير", "غبي", "कमीना", "मूर्ख", "chó chết", "đồ ngu", "orospu", "şerefsiz", "bangsat", "goblok",
];

const AD_WORDS: &[&str] = &[
    "加微信", "加我微信", "加 v", "加v", "vx", "v信", "私聊我", "低价出售", "限时优惠", "秒杀", "返利", "刷单", "兼职日赚", "免费领取", "扫码",
    "add me on wechat", "whatsapp me", "telegram me", "dm me", "buy now", "limited offer", "discount code", "free gift", "click here", "cheap",
    "скидк", "купить", "заказать", "пиши в лс", "дешевле", "広告", "購入", "割引", "連絡して", "광고", "구매", "할인", "문의",
    "compra ahora", "descuento", "escríbeme", "gratis", "acheter", "promo", "contactez-moi", "gratuit", "jetzt kaufen", "rabatt", "schreib mir", "gratis",
    "compre agora", "desconto", "chama no privado", "grátis", "compra subito", "sconto", "scrivimi", "gratis",
    "اشتري", "خصم", "راسلني", "مجانا", "खरीदें", "छूट", "मुझे संदेश", "मुफ़्त", "mua ngay", "giảm giá", "nhắn mình", "miễn phí",
    "hemen al", "indirim", "bana yaz", "ücretsiz", "beli sekarang", "diskon", "chat aku", "gratis",
];

fn cn_digit(c: char) -> Option<u32> {
    Some(match c {
        '零' | '〇' => 0, '一' => 1, '二' | '两' => 2, '三' => 3, '四' => 4,
        '五' => 5, '六' => 6, '七' => 7, '八' => 8, '九' => 9, _ => return None,
    })
}
fn is_cn_num(c: char) -> bool {
    cn_digit(c).is_some() || matches!(c, '十' | '百' | '千')
}
/// 中文数字转阿拉伯数字：一百二十三 → 123，十一 → 11
fn cn_to_u32(s: &str) -> Option<u32> {
    let mut total = 0u32;
    let mut cur = 0u32;
    let mut any = false;
    for ch in s.chars() {
        if let Some(d) = cn_digit(ch) {
            cur = d; any = true;
        } else if ch == '十' {
            if cur == 0 { cur = 1; }
            total += cur * 10; cur = 0; any = true;
        } else if ch == '百' {
            if cur == 0 { cur = 1; }
            total += cur * 100; cur = 0; any = true;
        } else if ch == '千' {
            if cur == 0 { cur = 1; }
            total += cur * 1000; cur = 0; any = true;
        } else if ch == '零' || ch == '〇' {
            cur = 0; any = true;
        } else {
            return None;
        }
    }
    if !any { return None; }
    Some(total + cur)
}
fn en_word_val(w: &str) -> Option<u32> {
    Some(match w {
        "zero" => 0, "one" => 1, "two" => 2, "three" => 3, "four" => 4, "five" => 5, "six" => 6, "seven" => 7,
        "eight" => 8, "nine" => 9, "ten" => 10, "eleven" => 11, "twelve" => 12, "thirteen" => 13,
        "fourteen" => 14, "fifteen" => 15, "sixteen" => 16, "seventeen" => 17, "eighteen" => 18,
        "nineteen" => 19, "twenty" => 20, "thirty" => 30, "forty" => 40, "fifty" => 50, "sixty" => 60,
        "seventy" => 70, "eighty" => 80, "ninety" => 90, "hundred" => 100, "thousand" => 1000,
        _ => return None,
    })
}
fn parse_en_num(raw: &str) -> Option<u32> {
    let parts: Vec<&str> = raw.split('-').collect();
    if parts.is_empty() { return None; }
    let mut total = 0u32;
    let mut cur = 0u32;
    for p in parts {
        let v = en_word_val(p)?;
        if v == 100 {
            cur = if cur == 0 { 1 } else { cur } * 100;
        } else if v == 1000 {
            total += (if cur == 0 { 1 } else { cur }) * 1000;
            cur = 0;
        } else {
            cur += v;
        }
    }
    Some(total + cur)
}
/// 把中文数字（十一、一百二十、两百）和英文数字（twenty-three、one hundred）统一成阿拉伯数字，
/// 便于同一套时间/字数/频次解析器处理自然语言。
fn normalize_numbers(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if is_cn_num(ch) {
            let mut j = i;
            while j < chars.len() && is_cn_num(chars[j]) { j += 1; }
            let seq: String = chars[i..j].iter().collect();
            // 「一点/一點」常表示“稍微”，不当作 1 点，避免「安静一点」被误判成静音时段
            let vague_yidian = seq == "一" && chars.get(j).map(|c| matches!(c, '点' | '點')).unwrap_or(false);
            if !vague_yidian {
                if let Some(n) = cn_to_u32(&seq) {
                    if n <= 99999 { out.push_str(&n.to_string()); i = j; continue; }
                }
            }
            out.push(ch); i += 1;
        } else if ch.is_ascii_alphabetic() {
            let mut j = i;
            while j < chars.len() && (chars[j].is_ascii_alphabetic() || chars[j] == '-') { j += 1; }
            let raw: String = chars[i..j].iter().collect();
            let low = raw.to_lowercase();
            if let Some(n) = parse_en_num(&low) {
                out.push_str(&n.to_string());
            } else {
                out.push_str(&raw);
            }
            i = j;
        } else {
            out.push(ch); i += 1;
        }
    }
    out
}
/// 句子分隔：句号/换行/分号/感叹号/问号/竖线为一句；英文句号保留数字小数
fn sentence_split(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    for i in 0..chars.len() {
        let ch = chars[i];
        let dot_break = ch == '.'
            && !(i > 0 && i + 1 < chars.len() && chars[i - 1].is_ascii_digit() && chars[i + 1].is_ascii_digit());
        if dot_break || matches!(ch, '\n' | '\r' | '。' | '；' | ';' | '！' | '!' | '?' | '？' | '|' | '｜') {
            if !cur.trim().is_empty() { out.push(cur.trim().to_string()); }
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    if !cur.trim().is_empty() { out.push(cur.trim().to_string()); }
    out
}
/// 同一句内的逗号/顿号子句（保留否定作用域：不要发广告，图片可以发）
fn clause_split(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if matches!(ch, '，' | ',' | '、') {
            if !cur.trim().is_empty() { out.push(cur.trim().to_string()); }
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    if !cur.trim().is_empty() { out.push(cur.trim().to_string()); }
    out
}
fn digits_in(s: &str) -> Vec<u32> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in s.chars() {
        if let Some(d) = ch.to_digit(10) {
            cur.push(char::from_digit(d, 10).unwrap_or('0'));
        } else if !cur.is_empty() {
            if let Ok(n) = cur.parse::<u32>() { out.push(n); }
            cur.clear();
        }
    }
    if !cur.is_empty() {
        if let Ok(n) = cur.parse::<u32>() { out.push(n); }
    }
    out
}
fn clamp_len(n: u32) -> usize {
    (n as usize).clamp(1, 5000)
}
#[allow(dead_code)]
fn parse_hhmm(s: &str) -> Option<u32> {
    let s = s.trim().replace('.', ":").replace('：', ":");
    let (h, m) = if let Some((a, b)) = s.split_once(':') {
        (a.trim().parse::<u32>().ok()?, b.trim().parse::<u32>().ok()?)
    } else if let Ok(h) = s.trim().parse::<u32>() {
        (h, 0)
    } else { return None };
    if h > 24 || m > 59 { return None; }
    Some((h % 24) * 60 + m)
}
fn adjust_ampm(h: u32, pm: bool, am: bool) -> u32 {
    if pm && h < 12 { h + 12 } else if am && h == 12 { 0 } else { h }
}
const AM_MARKERS: &[&str] = &["凌晨", "半夜", "午夜", "清晨", "早上", "上午", "早晨", "午前", "오전", "am", "morning", "dawn", "midnight"];
const PM_MARKERS: &[&str] = &["下午", "晚上", "傍晚", "夜里", "夜间", "今晚", "深夜", "中午", "午後", "오후", "pm", "night", "evening", "afternoon", "noon"];
fn find_char_positions(s: &str, tok: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let short_ascii = tok.len() <= 4 && tok.is_ascii() && tok.chars().all(|c| c.is_ascii_alphabetic());
    let mut from = 0usize;
    while from < s.len() {
        let Some(rel) = s[from..].find(tok) else { break; };
        let i = from + rel;
        let j = i + tok.len();
        let ok = if short_ascii {
            let before_ok = s[..i].chars().next_back().map(|c| !c.is_alphanumeric()).unwrap_or(true);
            let after_ok = s[j..].chars().next().map(|c| !c.is_alphanumeric()).unwrap_or(true);
            before_ok && after_ok
        } else { true };
        if ok {
            out.push(s[..i].chars().count());
        }
        from = j;
    }
    out
}
/// 只看紧邻数字的上午/下午标记（前缀结尾或后缀开头），避免把后面的「晚上」算到前一个数字上
fn nearest_ampm(prefix: &str, tail: &str) -> (bool, bool) {
    let p = prefix.trim_end_matches(|c: char| c.is_whitespace());
    let mut best: Option<(usize, bool)> = None;
    for (list, pm) in [(AM_MARKERS, false), (PM_MARKERS, true)] {
        for m in list {
            if p.ends_with(m) {
                // a.m./p.m. 也算
                let dist = 0usize;
                if best.map(|(d, _)| dist <= d).unwrap_or(true) { best = Some((dist, pm)); }
            }
            let t = tail.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '点' | '點' | '时' | '時' | '시' | 'h' | 'H'));
            if t.starts_with(m) {
                let dist = 1usize;
                if best.map(|(d, _)| dist < d).unwrap_or(true) { best = Some((dist, pm)); }
            }
        }
    }
    // 「p.m.」/「a.m.」常见写法
    if p.ends_with("p.m.") { best = Some((0, true)); }
    if p.ends_with("a.m.") { best = Some((0, false)); }
    let t = tail.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '点' | '點' | '时' | '時' | '시' | 'h' | 'H'));
    if t.starts_with("p.m.") && best.map(|(d, _)| 1 < d).unwrap_or(true) { best = Some((1, true)); }
    if t.starts_with("a.m.") && best.map(|(d, _)| 1 < d).unwrap_or(true) { best = Some((1, false)); }
    match best { Some((_, true)) => (false, true), Some((_, false)) => (true, false), None => (false, false) }
}

/// 从文本中抽出时间段（支持 23:00-07:00、23点到7点、十一点到早上七点、11pm–7am、23h-7h、跨午夜）
fn parse_quiet_range(s: &str) -> Option<(u32, u32)> {
    let low = s.to_lowercase();
    let chars: Vec<char> = low.chars().collect();
    let mut times: Vec<u32> = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let mut j = i;
            while j < chars.len() && chars[j].is_ascii_digit() { j += 1; }
            let h: u32 = chars[i..j].iter().collect::<String>().parse().unwrap_or(99);
            let mut cur = j;
            let mut m: u32 = 0;
            if cur < chars.len() && (chars[cur] == ':' || chars[cur] == '：' || chars[cur] == '.') {
                let mut k = cur + 1;
                let mut md = String::new();
                while k < chars.len() && chars[k].is_ascii_digit() && md.len() < 2 { md.push(chars[k]); k += 1; }
                if let Ok(mm) = md.parse::<u32>() { m = mm; cur = k; }
            }
            let mut after = cur;
            let mut skipped = 0;
            while after < chars.len() && (matches!(chars[after], 'h' | ' ' | '时' | '時' | '點' | '点' | '시' | '시') || chars[after] == '\t') && skipped < 4 {
                after += 1; skipped += 1;
            }
            let prefix: String = chars[i.saturating_sub(6)..i].iter().collect();
            let tail_end = (after + 6).min(chars.len());
            let tail: String = chars[after..tail_end].iter().collect();
            let (am, pm) = nearest_ampm(&prefix, &tail);
            // 只接受明显是时间的数字：23:00 / 23点 / 23h / 11pm / 23-7 / 23到7 / 23 to 7
            let has_colon = j < chars.len() && (chars[j] == ':' || chars[j] == '：' || chars[j] == '.');
            let next_nonspace = chars.get(after).copied().unwrap_or(' ');
            let prev_nonspace = chars[..i].iter().rev().find(|c| !c.is_whitespace()).copied().unwrap_or(' ');
            let unit_follow = matches!(next_nonspace, 'h' | 'H' | '时' | '時' | '點' | '点' | '시');
            let words_after: String = chars[after..(after + 8).min(chars.len())].iter().collect::<String>().to_lowercase();
            let words_before: String = chars[i.saturating_sub(8)..i].iter().collect::<String>().to_lowercase();
            let range_prev = ['-', '–', '—', '~', '到', '至', 'a', 'à'].contains(&prev_nonspace)
                || ["до ", "から", "부터", "hasta ", "sampai ", "من ", "إلى "].iter().any(|w| words_before.ends_with(w));
            let range_next = ['-', '–', '—', '~', '到', '至'].contains(&next_nonspace);
            let range_word = [" to ", " until ", " till ", " bis ", " a ", " à ", " au ", " - ", "—"].iter().any(|w| words_after.starts_with(w.trim_start()) || words_after.starts_with(w))
                || words_before.ends_with("to ") || words_before.ends_with("a ") || words_before.ends_with("à ") || words_before.ends_with("до ") || words_before.ends_with("から") || words_before.ends_with("부터") || words_before.ends_with("hasta ") || words_before.ends_with("sampai ");
            let is_time_like = has_colon || unit_follow || am || pm || range_prev || range_next || range_word;
            if is_time_like && h <= 24 && m <= 59 {
                let h2 = adjust_ampm(h, pm, am);
                if h2 <= 23 { times.push(h2 * 60 + m); }
            }
            i = after.max(j).max(i + 1);
        } else {
            i += 1;
        }
    }
    if times.len() >= 2 {
        let a = times[0];
        let b = times[1];
        if a != b { return Some((a, b)); }
    }
    None
}
// ---- 否定 / 肯定作用域 ----
fn is_denied(cl: &str) -> bool {
    if has_any(cl, DENY) { return true; }
    // 单独的「别」：排除 特别/分别/别人/别的 等非否定用法
    let chars: Vec<char> = cl.chars().collect();
    for i in 0..chars.len() {
        if chars[i] == '别' {
            if i > 0 && matches!(chars[i - 1], '特' | '分' | '区' | '个' | '类' | '级' | '性' | '离' | '告' | '差' | '辨' | '识' | '送') { continue; }
            let next = chars.get(i + 1).copied().unwrap_or(' ');
            if matches!(next, '人' | '的' | '处' | '国' | '样' | '致' | '名' | '墅' | '扭' | '具' | '称' | '号') { continue; }
            return true;
        }
    }
    false
}
fn is_affirmative(cl: &str) -> bool {
    has_any(cl, &[
        "可以", "允许", "能发", "可发", "仅限", "仅允许", "除外", "除了", "但是", "不过", "以外", "除此之外",
        "except", "but", "however", "allowed", "may", "permit", "exception", "except for", "other than",
        "salvo", "excepto", "sauf", "außer", "ausser", "tranne", "eccetto", "ما عدا", "के अलावा", "ngoại trừ", "hariç", "kecuali",
    ])
}
#[derive(Default, Clone, Copy, PartialEq, Eq)]
struct Targets {
    links: bool,
    ads: bool,
    images: bool,
    video: bool,
    audio: bool,
    file: bool,
    profanity: bool,
    caps: bool,
    everyone: bool,
}
impl Targets {
    fn merge(&mut self, o: Targets) {
        self.links |= o.links; self.ads |= o.ads; self.images |= o.images; self.video |= o.video;
        self.audio |= o.audio; self.file |= o.file; self.profanity |= o.profanity;
        self.caps |= o.caps; self.everyone |= o.everyone;
    }
}
fn apply_targets(r: &mut CompiledRules, t: Targets) {
    if t.links { r.no_links = true; }
    if t.ads { r.no_ads = true; }
    if t.images { r.no_images = true; }
    if t.video { r.no_video = true; }
    if t.audio { r.no_audio = true; }
    if t.file { r.no_files = true; }
    if t.profanity { r.no_profanity = true; }
    if t.caps { r.no_caps = true; }
    if t.everyone { r.no_everyone = true; }
}
const CIVILITY: &[&str] = &[
    "文明", "礼貌", "尊重", "友善", "友好", "和谐", "客气", "素质", "respect", "respectful", "polite", "civil",
    "friendly", "be nice", "kind", "уважен", "вежлив", "礼儀", "예의", "respeto", "civismo", "höflich", "freundlich",
    "educado", "gentile", "احترام", "सम्मान", "tôn trọng", "saygı", "hormat",
];
const ONLY_TEXT: &[&str] = &[
    "只能发文字", "只发文字", "只允许文字", "仅限文字", "仅允许文字", "只能聊天", "只聊天", "只聊文字", "文字聊天",
    "只允许文字聊天", "只能发纯文字", "不要发媒体", "only text", "text only", "texts only", "only allow text",
    "only text messages", "solo texto", "sólo texto", "txt seulement", "nur text", "apenas texto", "solo testo",
    "texto apenas", "テキストのみ", "文字のみ", "텍스트만", "نص فقط", "केवल टेक्स्ट", "chỉ văn bản", "sadece metin", "hanya teks",
];
const VAGUE_LEN: &[&str] = &[
    "太长", "过长", "太啰嗦", "简短", "短一点", "短一些", "长话短说", "言简意赅", "别写太长", "不要长篇大论", "简洁", "精炼",
    "keep it short", "too long", "too verbose", "short messages", "must be short", "be short", "short", "brief", "concise", "succinct", "сократ", "коротк",
    "短く", "간단", "breve", "concis", "kurz", "باختصار", "संक्षिप्त", "ngắn gọn", "kısa", "singkat",
];
const MASS_MENTION: &[&str] = &[
    "@全体成员", "@所有人", "@全员", "@all", "@everyone", "at全体", "at所有人", "全体成员", "所有人", "全员",
    "everyone", "all members", "all users", "todos", "todo el mundo", "tout le monde", "alle mitglieder", "все",
    "全員", "전체", "الجميع", "सभी", "tất cả", "herkes", "semua orang",
];
const TOPIC_CUES: &[&str] = &[
    "讨论", "谈论", "提及", "提到", "谈起", "聊", "谈", "涉及", "话题", "关于", "内容",
    "talk about", "discuss", "mention", "bring up", "topic", "about", "speak about",
    "parler de", "discuter de", "hablar de", "discutir", "reden über", "sprechen über", "falar sobre", "discutir sobre",
    "parlare di", "discutere di", "تحدث عن", "चर्चा", "bahset", "bicarakan", "nói về", "thảo luận",
];
const TOPIC_STOP: &[&str] = &[
    "广告", "链接", "推广", "引流", "二维码", "图片", "视频", "语音", "文件", "内容", "东西", "事情", "话题", "消息", "信息",
    "任何", "有关", "关于", "话题的", "stuff", "things", "content", "topic", "topics", "messages", "anything", "everything",
    "something", "it", "this", "that", "ads", "links", "spam",
];
const CHAR_UNITS: &[&str] = &[
    "字", "char", "character", "characters", "symbol", "символ", "文字", "글자", "caract", "caratt", "zeichen",
    "حرف", "अक्षर", "ký tự", "karakter", "chữ", "букв", "zīmes", "znak", "zeichen",
];
struct ClauseInfo {
    targets: Targets,
    denied: bool,
    affirmative: bool,
    text_only: bool,
    has_topic_cue: bool,
}
fn add_ban(seen: &mut Vec<String>, w: &str) {
    let t = w.trim().trim_matches(|c: char| !c.is_alphanumeric() && !matches!(c, '\u{4e00}'..='\u{9fff}'));
    if t.is_empty() || t.chars().count() > 24 { return; }
    let low = t.to_lowercase();
    if TOPIC_STOP.iter().any(|s| low == s.to_lowercase()) { return; }
    if !seen.iter().any(|x| x.eq_ignore_ascii_case(t)) { seen.push(t.to_string()); }
}
fn extract_topics(clause: &str, has_cue: bool) -> Vec<String> {
    let mut rest = clause.trim().to_string();
    if has_cue {
        let mut found: Option<(usize, usize)> = None;
        for cue in TOPIC_CUES {
            if let Some(pos) = rest.find(cue) {
                let end = pos + cue.len();
                if found.map(|(p, _)| pos < p).unwrap_or(true) { found = Some((pos, end)); }
            }
        }
        if let Some((_, end)) = found { rest = rest[end..].trim().to_string(); }
    }
    for lead in ["关于", "有关", "任何", "话题", "内容", "的", "以及", "还有", "和", "与", "及", "about", "anything", "related to", "regarding"] {
        if let Some(x) = rest.strip_prefix(lead) { rest = x.trim().to_string(); }
    }
    // 去掉逗号后的说明，如「不要聊游戏，也不要发广告」只剩「游戏」
    let mut out = Vec::new();
    for part in rest.split(|c: char| matches!(c, ',' | '，' | '、' | '和' | '与' | '及' | '/' | '|' | ';' | '；' | ' ' | '\t')) {
        let mut p = part.trim().trim_matches(|c: char| !c.is_alphanumeric() && !matches!(c, '\u{4e00}'..='\u{9fff}')).to_string();
        for w in ["以及", "或者", "还有", "and", "or"] {
            p = p.replace(w, "");
        }
        let p = p.trim().to_string();
        if p.is_empty() || p.chars().count() > 16 || p.chars().all(|c| c.is_ascii_digit()) { continue; }
        if TOPIC_STOP.iter().any(|s| p.eq_ignore_ascii_case(s)) { continue; }
        if !out.iter().any(|x: &String| x.eq_ignore_ascii_case(&p)) { out.push(p); }
    }
    out
}
fn has_count_unit(s: &str) -> bool {
    has_any(s, &[
        "条", "次", "消息", "信息", "messages", "message", "msg", "msgs", "mensagem", "mensagens", "mensajes", "nachrichten",
        "сообщен", "메시지", "메세지", "संदेश", "tin nhắn", "messaggio", "messaggi", "رسائل", "mesaj", "pesan", "mesajlar",
    ])
}
fn find_time_unit(s: &str) -> Option<(usize, usize, u32)> {
    let mut units: Vec<(&str, u32)> = vec![
        ("小时", 3600), ("小時", 3600), ("hours", 3600), ("hour", 3600), ("час", 3600), (" Stunden", 3600), ("stunde", 3600),
        ("時間", 3600), ("시간", 3600), ("horas", 3600), ("hora", 3600), ("heures", 3600), ("heure", 3600), ("stunden", 3600),
        ("ساعة", 3600), ("ساعات", 3600), ("घंटा", 3600), ("घंटे", 3600), ("giờ", 3600), ("saat", 3600), ("jam", 3600),
        ("分钟", 60), ("分鐘", 60), ("minutes", 60), ("minute", 60), ("минут", 60), ("minutos", 60), ("minuto", 60), ("분", 60),
        ("دقيقة", 60), ("دقائق", 60), ("मिनट", 60), ("phút", 60), ("dakika", 60), ("menit", 60), ("min", 60),
        ("秒钟", 1), ("秒", 1), ("seconds", 1), ("second", 1), ("секунд", 1), ("secondes", 1), ("seconde", 1), ("segundos", 1), ("segundo", 1),
        ("sekunden", 1), ("sekunde", 1), ("ثانية", 1), ("ثواني", 1), ("सेकंड", 1), ("giây", 1), ("saniye", 1), ("detik", 1), ("sec", 1), ("초", 1),
        ("天", 86400), ("days", 86400), ("day", 86400), ("день", 86400), ("дня", 86400), ("дней", 86400), ("jours", 86400), ("jour", 86400),
        ("días", 86400), ("día", 86400), ("dia", 86400), ("dias", 86400), ("tage", 86400), ("tag", 86400), ("giorno", 86400), ("giorni", 86400),
        ("يوم", 86400), ("أيام", 86400), ("दिन", 86400), ("ngày", 86400), ("gün", 86400), ("hari", 86400),
        ("周", 604800), ("week", 604800), ("недел", 604800), ("週間", 604800), ("주", 604800), ("semana", 604800), ("semaine", 604800),
        ("woche", 604800), ("settimana", 604800), ("أسبوع", 604800), ("सप्ताह", 604800), ("tuần", 604800), ("hafta", 604800), ("minggu", 604800),
    ];
    // 长单位优先，避免「分钟」被「分」/「min」误匹配；按字符长度降序
    units.sort_by_key(|(u, _)| std::cmp::Reverse(u.chars().count()));
    for (u, mult) in units {
        if let Some(pos) = s.find(u) {
            // 单字「天/日」等不匹配「每天/今天/明天」里的时间单位？「每天」需要保留
            return Some((pos, u.len(), mult));
        }
    }
    None
}
/// 解析单个子句的直接规则（字数/刷屏/@/禁词/前缀），返回目标类别与否定状态供作用域处理
fn parse_clause(wc: &str, oc: &str, r: &mut CompiledRules, seen_ban: &mut Vec<String>) -> ClauseInfo {
    let denied = is_denied(wc);
    let affirmative = !denied && is_affirmative(wc);
    let targets = Targets {
        links: has_any(wc, LINKS),
        ads: has_any(wc, ADS),
        images: has_any(wc, MEDIA_IMAGE),
        video: has_any(wc, MEDIA_VIDEO),
        audio: has_any(wc, MEDIA_AUDIO),
        file: has_any(wc, MEDIA_FILE),
        profanity: has_any(wc, PROFANITY),
        caps: has_any(wc, CAPS),
        everyone: has_any(wc, MASS_MENTION),
    };
    let text_only = has_any(wc, ONLY_TEXT);
    let has_topic_cue = has_any(wc, TOPIC_CUES);
    let nums = digits_in(wc);
    // 1) 字数限制：字/字符单位，或长度关键词 + 数字；排除时间/条数/@人数
    let char_unit = has_any(wc, CHAR_UNITS);
    let other_unit = has_any(wc, &[
        "分钟", "秒", "条", "次", "个人", "个", "人", "words", "word", "句子", "行", "minute", "second", "times", "people",
        "messages", "msg", "hours", "hour", "天", "days", "day",
    ]);
    if (has_any(wc, LENGTH) || char_unit) && !nums.is_empty() {
        let not_len = other_unit && !char_unit;
        if !not_len {
            if let Some(&n) = nums.iter().find(|&&n| n >= 1 && n <= 5000) {
                r.max_length = Some(r.max_length.map(|x| x.min(clamp_len(n))).unwrap_or(clamp_len(n)));
            }
        }
    }
    if has_any(wc, VAGUE_LEN) && r.max_length.is_none() {
        r.max_length = Some(200);
    }
    // 2) 刷屏频率：需要时间单位或条数单位，支持自然语言「每10秒最多3条」「每天最多5条」「每分钟3条」
    let time_unit = find_time_unit(wc);
    let count_unit = has_count_unit(wc);
    let rate_word = has_any(wc, &["最多", "不超过", "别超过", "只能", "只许", "不能超过", "限制", "上限", "每", "max", "maximum", "limit", "at most", "no more than", "per", "up to"]);
    let flood_trigger = has_any(wc, FLOOD)
        || (time_unit.is_some() && (rate_word || count_unit))
        || (time_unit.is_none() && count_unit && !nums.is_empty()
            && (rate_word || has_any(wc, &["连发", "只能发", "只许发", "每"])));
    if flood_trigger {
        let parsed: Option<(u32, u32)> = if let Some((pos, ulen, mult)) = time_unit {
            let left = digits_in(&wc[..pos.min(wc.len())]);
            let right = digits_in(&wc[pos.saturating_add(ulen).min(wc.len())..]);
            if left.len() >= 2 {
                Some((left[0], left[left.len() - 1] * mult))
            } else if left.len() == 1 && !right.is_empty() {
                Some((right[0], left[0] * mult))
            } else if left.len() == 1 {
                Some((left[0], mult))
            } else if !right.is_empty() {
                Some((right[0], mult))
            } else { None }
        } else if flood_trigger {
            let n = nums.first().copied().unwrap_or(5);
            Some((n, 60))
        } else { None };
        if let Some((raw_n, raw_w)) = parsed {
            let n = raw_n.clamp(1, 100);
            let w = raw_w.clamp(1, 604800);
            // 多条频率规则时整条保留“平均更严格”的那一条，避免把两条拼成用户没写过的第三条
            match r.flood_limit {
                Some(on) if r.flood_window > 0 => {
                    let ow = r.flood_window;
                    if (n as u64) * (ow as u64) < (on as u64) * (w as u64) {
                        r.flood_limit = Some(n);
                        r.flood_window = w;
                    }
                }
                _ => { r.flood_limit = Some(n); r.flood_window = w; }
            }
        }
    }
    // 3) @ 次数上限
    if (has_any(wc, MENTIONS) || wc.contains('@')) && !nums.is_empty() {
        if let Some(&n) = nums.iter().find(|&&n| n <= 100) {
            let has_limit_cue = has_any(wc, &["最多", "上限", "只能", "不超过", "限制", "max", "limit", "at most"]) || wc.contains('@');
            if has_limit_cue {
                r.max_mentions = Some(r.max_mentions.map(|x| x.min(n as usize)).unwrap_or(n as usize));
            }
        }
    }
    // 4) 禁词：引号优先；否则取「禁词：xxx, yyy」/「禁止出现 xxx」后面的词
    if has_any(wc, BAN_WORDS) {
        let mut found: Vec<String> = Vec::new();
        for q in ['"', '\'', '“', '”', '「', '」', '『', '』'] {
            let parts: Vec<&str> = oc.split(q).collect();
            if parts.len() >= 3 {
                for p in parts.iter().skip(1).step_by(2) {
                    let t = p.trim();
                    if !t.is_empty() && t.chars().count() <= 24 { found.push(t.to_string()); }
                }
            }
        }
        if found.is_empty() {
            for sep in [':', '：', '=', '是', '为'] {
                if let Some((_, rest)) = oc.split_once(sep) {
                    for w in rest.split(|c: char| matches!(c, ',' | '，' | '、' | ' ' | '/' | '|' | ';' | '；')) {
                        if !w.trim().is_empty() { found.push(w.trim().to_string()); }
                    }
                    if !found.is_empty() { break; }
                }
            }
        }
        if found.is_empty() {
            // 「禁止出现加微信」这类无标点短句：取禁词提示词之后的剩余内容
            for cue in BAN_WORDS {
                if let Some(pos) = wc.find(cue) {
                    let rest = oc.get(pos + cue.len()..).unwrap_or("").trim();
                    let mut rest = rest.trim_start_matches(|c: char| matches!(c, ':' | '：' | '=' | ' '));
                    loop {
                        let t = rest.trim_start_matches(|c: char| matches!(c, '说' | '写' | '发' | '带'));
                        if let Some(x) = t.strip_prefix("出现") { rest = x.trim_start(); } else { rest = t; break; }
                    }
                    if !rest.is_empty() && rest.chars().count() <= 12 {
                        for w in rest.split(|c: char| matches!(c, ',' | '，' | '、' | ' ' | '/' | '|')) {
                            if !w.trim().is_empty() { found.push(w.trim().to_string()); }
                        }
                    }
                    break;
                }
            }
        }
        for w in found { add_ban(seen_ban, &w); }
    }
    // 5) 前缀要求：引号 / 冒号 / 「以 X 开头」/「开头加 X」/「start with X」
    if has_any(wc, PREFIX) {
        let mut p: Option<String> = None;
        for q in ['"', '\'', '“', '”', '「', '」', '『', '』'] {
            let parts: Vec<&str> = oc.split(q).collect();
            if parts.len() >= 3 {
                let t = parts[1].trim();
                if !t.is_empty() && t.chars().count() <= 24 { p = Some(t.to_string()); break; }
            }
        }
        if p.is_none() {
            if let (Some(a), Some(b)) = (wc.find('以'), wc.find("开头")) {
                if a < b {
                    let t = oc.get(a + '以'.len_utf8()..b).unwrap_or("").trim();
                    if !t.is_empty() && t.chars().count() <= 24 { p = Some(t.to_string()); }
                }
            }
        }
        if p.is_none() {
            for sep in [":", "：", "=", "为", "是", "加", "带", "with"] {
                if let Some((_, rest)) = oc.split_once(sep) {
                    let t = rest.trim().split_whitespace().next().unwrap_or("").trim()
                        .trim_matches(|c: char| matches!(c, '"' | '\'' | '“' | '”' | '「' | '」' | '『' | '』' | '，' | ',' | '。'));
                    if !t.is_empty() && t.chars().count() <= 24 { p = Some(t.to_string()); break; }
                }
            }
        }
        if let Some(x) = p { r.require_prefix = Some(x); }
    }
    ClauseInfo { targets, denied, affirmative, text_only, has_topic_cue }
}
/// 解析自然语言 + 自定义规则
pub fn compile(input: &GroupRules) -> CompiledRules {
    let mut r = CompiledRules { flood_window: 0, ..Default::default() };
    let mut seen_ban: Vec<String> = Vec::new();
    for raw_line in input.text.lines() {
        let orig_line = raw_line.trim();
        if orig_line.is_empty() { continue; }
        let low_orig = orig_line.to_lowercase();
        // 行级引号禁词（跨逗号/顿号也能收全）
        if has_any(&low_orig, BAN_WORDS) {
            for qpair in [('"', '"'), ('\'', '\''), ('“', '”'), ('「', '」'), ('『', '』')] {
                let parts: Vec<&str> = orig_line.split(qpair.0).collect();
                if parts.len() >= 3 {
                    for (idx, p) in parts.iter().enumerate().skip(1) {
                        if idx % 2 == 1 {
                            let t = p.trim().trim_end_matches(qpair.1);
                            if !t.is_empty() && t.chars().count() <= 24 {
                                add_ban(&mut seen_ban, t);
                            }
                        }
                    }
                }
            }
        }
        let work_line = normalize_numbers(orig_line);
        let osents = sentence_split(orig_line);
        let wsents = sentence_split(&work_line);
        let aligned_s = osents.len() == wsents.len();
        let sent_count = osents.len().max(if aligned_s { 0 } else { wsents.len() });
        for si in 0..sent_count {
            let os = osents.get(si).map(|x| x.as_str()).unwrap_or("");
            let ws = if aligned_s {
                wsents.get(si).map(|x| x.as_str()).unwrap_or(os)
            } else {
                wsents.get(si).map(|x| x.as_str()).unwrap_or(os)
            };
            let wlow = ws.to_lowercase();
            let before = r.clone();
            let before_ban = seen_ban.len();
            // 句子级静音时段：支持逗号隔开的「晚上11点后别吵，早上7点前可以」
            let two_times = parse_quiet_range(ws).is_some();
            let quiet_intent = has_any(&wlow, QUIET)
                || (two_times && (is_denied(&wlow) || has_any(&wlow, &["安静", "休息", "勿扰", "sleep", "rest", "close"])));
            if quiet_intent {
                if let Some((a, b)) = parse_quiet_range(ws) {
                    if r.quiet_start.is_none() { r.quiet_start = Some(a); r.quiet_end = Some(b); }
                }
            }
            let ocl = clause_split(os);
            let wcl = clause_split(ws);
            let aligned_c = ocl.len() == wcl.len();
            let mut pending = Targets::default();
            let mut deny_active = false;
            let mut topic_active = false;
            for ci in 0..wcl.len() {
                let wc = wcl[ci].to_lowercase();
                let oc = if aligned_c { ocl.get(ci).map(|x| x.as_str()).unwrap_or(os) } else { os };
                let info = parse_clause(&wc, oc, &mut r, &mut seen_ban);
                let denied = info.denied;
                let affirmative = info.affirmative;
                // 文明用语：可直接触发（请保持友善），也可在否定作用域里触发（禁止骂人）
                if info.targets.profanity && (denied || has_any(&wc, CIVILITY)) {
                    r.no_profanity = true;
                }
                // 话题/主题禁词：「不要聊游戏和股票」「禁止讨论彩票」
                if !affirmative {
                    let do_topic = topic_active || (denied && (info.has_topic_cue || has_any(&wc, TOPIC_CUES)));
                    if do_topic {
                        let terms = extract_topics(&wc, info.has_topic_cue);
                        let mut added = false;
                        for t in terms {
                            let n0 = seen_ban.len();
                            add_ban(&mut seen_ban, &t);
                            if seen_ban.len() > n0 { added = true; }
                        }
                        if info.has_topic_cue || added { topic_active = true; }
                    }
                } else {
                    topic_active = false;
                }
                // 否定作用域：目标列举 + 否定谓词；「广告和链接请私聊，群里不要发」也能命中
                if affirmative {
                    // 后出现的「可以发图片/链接可以发」覆盖之前的禁止
                    if info.targets.links { r.no_links = false; }
                    if info.targets.ads { r.no_ads = false; }
                    if info.targets.images { r.no_images = false; }
                    if info.targets.video { r.no_video = false; }
                    if info.targets.audio { r.no_audio = false; }
                    if info.targets.file { r.no_files = false; }
                    if info.targets.profanity { r.no_profanity = false; }
                    if info.targets.caps { r.no_caps = false; }
                    if info.targets.everyone { r.no_everyone = false; }
                    deny_active = false;
                    pending = Targets::default();
                } else if denied {
                    let mut all = pending;
                    all.merge(info.targets);
                    apply_targets(&mut r, all);
                    pending = Targets::default();
                    deny_active = true;
                } else if deny_active {
                    apply_targets(&mut r, info.targets);
                } else {
                    pending.merge(info.targets);
                }
                if info.text_only {
                    r.no_images = true;
                    r.no_video = true;
                    r.no_audio = true;
                    r.no_files = true;
                }
            }
            let mut after_cmp = r.clone();
            after_cmp.notes = before.notes.clone();
            let changed = after_cmp != before || seen_ban.len() != before_ban;
            if !changed {
                let directive = is_denied(&wlow)
                    || has_any(&wlow, &["必须", "需要", "请", "大家", "统一", "只能", "仅", "只聊", "只允许", "只发", "新人", "进群", "入群", "改名片", "must", "require", "please", "should", "不许", "勿", "严禁"]);
                if directive && !os.is_empty() && os.chars().count() <= 80 {
                    let note = format!("未自动执行：{}", os.trim());
                    if !r.notes.iter().any(|x| x == &note) { r.notes.push(note); }
                }
            }
        }
    }
    r.banned_words = seen_ban;
    if r.flood_window == 0 { r.flood_window = 10; }
    // 自定义精确规则
    for raw in &input.custom {
        let line = raw.trim();
        if line.is_empty() { continue; }
        let (k, v) = match line.split_once('=').or_else(|| line.split_once('＝')).or_else(|| line.split_once(':')) {
            Some((a, b)) => (a.trim().to_lowercase(), b.trim().to_string()),
            None => (line.to_lowercase(), String::new()),
        };
        let truthy = || -> bool {
            let vv = v.trim().to_lowercase();
            vv.is_empty() || matches!(vv.as_str(), "1" | "true" | "on" | "yes" | "开" | "是" | "启用")
        };
        let nums = digits_in(&v);
        match k.as_str() {
            "max_length" | "max_chars" | "length" | "字数" | "长度" | "maxlen" => {
                if let Some(&n) = nums.first() { r.max_length = Some(clamp_len(n)); }
            }
            "flood" | "刷屏" | "rate" | "flood_limit" => {
                let n = nums.first().copied().unwrap_or(5).clamp(1, 100);
                let w = if v.to_lowercase().contains('m') { 60 } else { 10 };
                let win = nums.get(1).copied().unwrap_or(w).clamp(1, 3600);
                r.flood_limit = Some(n);
                r.flood_window = win;
            }
            "quiet" | "quiet_hours" | "夜间" | "静音" => {
                if let Some((a, b)) = parse_quiet_range(&v) { r.quiet_start = Some(a); r.quiet_end = Some(b); }
            }
            "no_links" | "ban_links" | "禁链" | "禁链接" => { r.no_links = truthy(); }
            "no_ads" | "ban_ads" | "禁广告" => { r.no_ads = truthy(); }
            "no_images" | "ban_images" | "禁图" | "禁图片" => { r.no_images = truthy(); }
            "no_video" | "ban_video" | "禁视频" => { r.no_video = truthy(); }
            "no_audio" | "ban_audio" | "禁语音" | "禁音频" => { r.no_audio = truthy(); }
            "no_files" | "ban_files" | "禁文件" => { r.no_files = truthy(); }
            "no_profanity" | "ban_profanity" | "禁脏话" | "文明用语" => { r.no_profanity = truthy(); }
            "no_caps" | "ban_caps" | "禁全大写" => { r.no_caps = truthy(); }
            "no_everyone" | "no_all" | "ban_everyone" | "禁全体" | "禁@全体" => { r.no_everyone = truthy(); }
            "only_text" | "text_only" | "只发文字" | "仅文字" => {
                if truthy() { r.no_images = true; r.no_video = true; r.no_audio = true; r.no_files = true; }
            }
            "max_mentions" | "mentions" | "@上限" | "提及上限" => {
                if let Some(&n) = nums.first() { r.max_mentions = Some(n.clamp(0, 100) as usize); }
            }
            "ban" | "ban_words" | "words" | "禁词" => {
                for w in v.split(|c: char| matches!(c, ',' | '，' | '、' | '|' | '｜')) {
                    add_ban(&mut r.banned_words, w);
                }
            }
            "prefix" | "require_prefix" | "前缀" => { if !v.is_empty() { r.require_prefix = Some(v); } }
            "allow_links" | "允许链接" => { if truthy() { r.no_links = false; } }
            _ => {
                if !r.notes.iter().any(|x| x == line) { r.notes.push(line.to_string()); }
            }
        }
    }
    r
}

/// 群规则展示/执行时需要的上下文
pub struct CheckCtx<'a> {
    /// 当前本地时间（距 0 点的分钟数），用于静音时段
    pub local_minutes: u32,
    /// 最近同一会话本人发送消息的时间戳（秒），用于刷屏判定；可传空
    pub recent_self_ts: &'a [i64],
    pub now: i64,
    /// 发送类型："text" | "image" | "video" | "audio" | "file"
    pub kind: &'a str,
}

fn count_mentions(text: &str) -> usize {
    let mut n = text.matches('@').count();
    if text.contains("@全体成员") || text.to_lowercase().contains("@everyone") || text.to_lowercase().contains("@all") {
        n = n.max(3);
    }
    n
}

fn is_caps_shout(text: &str) -> bool {
    let mut letters = 0usize;
    let mut upper = 0usize;
    for ch in text.chars() {
        if ch.is_alphabetic() {
            letters += 1;
            if ch.is_uppercase() { upper += 1; }
        }
    }
    letters >= 8 && (upper as f32 / letters as f32) >= 0.7
}

fn has_url(text: &str) -> bool {
    let low = text.to_lowercase();
    if low.contains("http://") || low.contains("https://") || low.contains("www.") { return true; }
    // 常见域名后缀（避免把 3.14 误判为链接）
    for tld in [".com", ".cn", ".net", ".org", ".io", ".me", ".top", ".xyz", ".cc", ".vip", ".ru", ".jp", ".kr", ".de", ".fr", ".uk", ".info", ".shop", ".link", ".app", ".dev"] {
        if low.contains(tld) { return true; }
    }
    false
}

/// 检查一条消息/文件是否符合群规则。返回 Err(中文原因) 表示应拦截。
fn has_mass_mention(text: &str) -> bool {
    let low = text.to_lowercase();
    low.contains("@全体成员") || low.contains("@所有人") || low.contains("@全员")
        || low.contains("@all") || low.contains("@everyone")
        || low.contains("＠全体成员") || low.contains("＠所有人") || low.contains("＠all") || low.contains("＠everyone")
}

pub fn check(compiled: &CompiledRules, ctx: &CheckCtx, text: &str, file_name: Option<&str>) -> Result<(), String> {
    // 0) 媒体类型规则（按 kind 与文件后缀）
    let k = ctx.kind;
    let name_low = file_name.unwrap_or("").to_lowercase();
    let mut kind = k.to_string();
    if kind == "file" {
        if name_low.ends_with(".png") || name_low.ends_with(".jpg") || name_low.ends_with(".jpeg") || name_low.ends_with(".gif") || name_low.ends_with(".webp") || name_low.ends_with(".bmp") {
            kind = "image".into();
        } else if name_low.ends_with(".mp4") || name_low.ends_with(".mov") || name_low.ends_with(".mkv") || name_low.ends_with(".webm") || name_low.ends_with(".avi") {
            kind = "video".into();
        } else if name_low.ends_with(".mp3") || name_low.ends_with(".wav") || name_low.ends_with(".ogg") || name_low.ends_with(".m4a") || name_low.ends_with(".opus") || name_low.ends_with(".amr") {
            kind = "audio".into();
        }
    }
    if kind != "text" {
        if r_no_media(compiled, &kind) {
            return Err(format!("群规则拦截：本群禁止发送{}", kind_label(&kind)));
        }
        return Ok(());
    }

    // 1) 静音时段
    if let (Some(a), Some(b)) = (compiled.quiet_start, compiled.quiet_end) {
        let m = ctx.local_minutes % 1440;
        let in_quiet = if a < b { m >= a && m < b } else { m >= a || m < b };
        if in_quiet {
            return Err(format!("群规则拦截：现在是静音时段（{}–{}{}），请稍后再发", fmt_hhmm(a), fmt_hhmm(b), if a > b { "，跨午夜" } else { "" }));
        }
    }

    // 2) 长度
    if let Some(max) = compiled.max_length {
        let n = text.chars().count();
        if n > max { return Err(format!("群规则拦截：消息最多 {max} 字（当前 {n} 字）")); }
    }

    // 3) 刷屏
    if let Some(limit) = compiled.flood_limit {
        let win = compiled.flood_window.max(1) as i64;
        let recent = ctx.recent_self_ts.iter().filter(|&&ts| ctx.now - ts < win && ts <= ctx.now + 5).count();
        if recent + 1 > limit as usize {
            return Err(format!("群规则拦截：{}最多发 {limit} 条，请慢一点", flood_win_label(compiled.flood_window)));
        }
    }

    // 4) 链接
    if compiled.no_links && has_url(text) {
        return Err("群规则拦截：本群禁止发链接/网址".into());
    }

    // 5) 广告
    if compiled.no_ads {
        let low = text.to_lowercase();
        if has_any(&low, AD_WORDS) {
            return Err("群规则拦截：本群禁止广告/推广/引流内容".into());
        }
    }

    // 6) 脏话
    if compiled.no_profanity {
        let low = text.to_lowercase();
        if has_any(&low, PROFANITY_WORDS) {
            return Err("群规则拦截：请文明用语，本群禁止脏话/人身攻击".into());
        }
    }

    // 7) 全大写
    if compiled.no_caps && is_caps_shout(text) {
        return Err("群规则拦截：本群禁止全大写刷屏".into());
    }

    // 8) @全体成员 / @ 次数
    if compiled.no_everyone && has_mass_mention(text) {
        return Err("群规则拦截：本群禁止 @全体成员 / @所有人".into());
    }
    if let Some(max) = compiled.max_mentions {
        let n = count_mentions(text);
        if n > max { return Err(format!("群规则拦截：一条消息最多 @{max} 人（当前 {n} 次）")); }
    }

    // 9) 禁词
    for w in &compiled.banned_words {
        if !w.is_empty() && text.to_lowercase().contains(&w.to_lowercase()) {
            return Err(format!("群规则拦截：命中禁词「{w}」"));
        }
    }

    // 10) 前缀
    if let Some(p) = &compiled.require_prefix {
        if !text.starts_with(p) {
            return Err(format!("群规则拦截：消息必须以「{p}」开头"));
        }
    }

    Ok(())
}

fn r_no_media(r: &CompiledRules, kind: &str) -> bool {
    match kind {
        "image" => r.no_images,
        "video" => r.no_video,
        "audio" => r.no_audio,
        _ => r.no_files,
    }
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "image" => "图片",
        "video" => "视频",
        "audio" => "语音/音频",
        _ => "文件",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comp(text: &str, custom: &[&str]) -> CompiledRules {
        compile(&GroupRules { text: text.into(), custom: custom.iter().map(|s| s.to_string()).collect() })
    }

    fn ctx<'a>(minutes: u32, recent: &'a [i64], kind: &'a str) -> CheckCtx<'a> {
        CheckCtx { local_minutes: minutes, recent_self_ts: recent, now: 1000, kind }
    }

    #[test]
    fn chinese_natural_rules() {
        let r = comp("本群禁止发广告和链接，不能发图片和视频，禁止骂人，最多 200 字，10 秒内最多发 3 条，晚上 23:00 到早上 7:00 静音", &[]);
        assert!(r.no_ads && r.no_links && r.no_images && r.no_video && r.no_profanity);
        assert_eq!(r.max_length, Some(200));
        assert_eq!(r.flood_limit, Some(3));
        assert_eq!(r.flood_window, 10);
        assert_eq!(r.quiet_start, Some(23 * 60));
        assert_eq!(r.quiet_end, Some(7 * 60));
        assert!(check(&r, &ctx(12 * 60, &[], "text"), "欢迎 http://a.com", None).is_err());
        assert!(check(&r, &ctx(12 * 60, &[], "text"), "加微信 低价出售", None).is_err());
        assert!(check(&r, &ctx(12 * 60, &[], "text"), "你个傻逼", None).is_err());
        assert!(check(&r, &ctx(23 * 60 + 30, &[], "text"), "晚上好", None).is_err());
        assert!(check(&r, &ctx(12 * 60, &[], "text"), "你好呀", None).is_ok());
    }

    #[test]
    fn english_rules() {
        let r = comp("No links, no ads, no images, no video, no audio, no files, no profanity, no all caps, max 120 characters, max 4 messages per minute, mentions max 2, quiet hours 23:00-07:00, banned words: \"spoil\", \"leak\"", &[]);
        assert!(r.no_links && r.no_ads && r.no_images && r.no_video && r.no_audio && r.no_files && r.no_profanity && r.no_caps);
        assert_eq!(r.max_length, Some(120));
        assert_eq!(r.flood_limit, Some(4));
        assert_eq!(r.flood_window, 60);
        assert_eq!(r.max_mentions, Some(2));
        assert_eq!(r.quiet_start, Some(23 * 60));
        assert_eq!(r.quiet_end, Some(7 * 60));
        assert!(r.banned_words.contains(&"spoil".to_string()) && r.banned_words.contains(&"leak".to_string()));
        assert!(check(&r, &ctx(12 * 60, &[], "text"), "visit www.example.com", None).is_err());
        assert!(check(&r, &ctx(12 * 60, &[], "text"), "THIS IS ALL CAPS SHOUTING", None).is_err());
        assert!(check(&r, &ctx(12 * 60, &[], "text"), "@a @b @c hi", None).is_err());
        assert!(check(&r, &ctx(12 * 60, &[], "text"), "spoil the ending", None).is_err());
        assert!(check(&r, &ctx(12 * 60, &[], "text"), "hello everyone", None).is_ok());
    }

    #[test]
    fn russian_japanese_korean_arabic_hindi_rules() {
        let ru = comp("Запрещены ссылки и реклама. Максимум 150 символов. Нельзя ругаться. флуд 2/10 секунд", &[]);
        assert!(ru.no_links && ru.no_ads && ru.no_profanity);
        assert_eq!(ru.max_length, Some(150));
        assert_eq!(ru.flood_limit, Some(2));

        let ja = comp("リンク禁止、広告禁止、画像禁止、動画禁止、暴言禁止、最大 80 文字、quiet hours 22:00-06:00", &[]);
        assert!(ja.no_links && ja.no_ads && ja.no_images && ja.no_video && ja.no_profanity);
        assert_eq!(ja.max_length, Some(80));
        assert_eq!(ja.quiet_start, Some(22 * 60));

        let ko = comp("링크 금지, 광고 금지, 이미지 금지, 욕설 금지, 최대 100 글자, 1분에 3 메시지, 조용한 시간 23:00-07:00", &[]);
        assert!(ko.no_links && ko.no_ads && ko.no_images && ko.no_profanity);
        assert_eq!(ko.max_length, Some(100));
        assert_eq!(ko.flood_limit, Some(3));
        assert_eq!(ko.flood_window, 60);
        assert_eq!(ko.quiet_start, Some(23 * 60));

        let ar = comp("ممنوع الروابط والإعلانات والصور والفيديو والملفات، الحد الأقصى 200 حرف، ساعات الهدوء 23:00-07:00", &[]);
        assert!(ar.no_links && ar.no_ads && ar.no_images && ar.no_video && ar.no_files);
        assert_eq!(ar.max_length, Some(200));
        assert_eq!(ar.quiet_start, Some(23 * 60));

        let hi = comp("लिंक मना है, विज्ञापन मना है, तस्वीर निषेध, गाली मना, अधिकतम 300 अक्षर", &[]);
        assert!(hi.no_links && hi.no_ads && hi.no_images && hi.no_profanity);
        assert_eq!(hi.max_length, Some(300));
    }

    #[test]
    fn custom_rules_and_fallback_notes() {
        let r = comp("", &["max_length=280", "flood=6/30", "ban=spam1, spam2", "no_links=1", "quiet=23:30-06:30", "prefix=#公告", "require_thinking=yes"]);
        assert_eq!(r.max_length, Some(280));
        assert_eq!(r.flood_limit, Some(6));
        assert_eq!(r.flood_window, 30);
        assert!(r.no_links);
        assert_eq!(r.quiet_start, Some(23 * 60 + 30));
        assert_eq!(r.quiet_end, Some(6 * 60 + 30));
        assert_eq!(r.require_prefix.as_deref(), Some("#公告"));
        assert_eq!(r.banned_words, vec!["spam1".to_string(), "spam2".to_string()]);
        assert_eq!(r.notes, vec!["require_thinking=yes".to_string()]);
        assert!(check(&r, &ctx(12 * 60, &[], "text"), "hello", None).is_err());
        assert!(check(&r, &ctx(12 * 60, &[], "text"), "#公告 你好", None).is_ok());
    }

    #[test]
    fn flood_and_media_kind() {
        let r = comp("", &["flood=2/10", "no_images=1", "no_video=1", "no_files=1"]);
        assert!(check(&r, &ctx(600, &[995, 998], "text"), "hi", None).is_err());
        assert!(check(&r, &ctx(600, &[900, 950], "text"), "hi", None).is_ok());
        assert!(check(&r, &ctx(600, &[], "image"), "x", None).is_err());
        assert!(check(&r, &ctx(600, &[], "file"), "x", Some("a.mp4")).is_err());
        assert!(check(&r, &ctx(600, &[], "file"), "x", Some("doc.pdf")).is_err());
    }

    #[test]
    fn every_language_samples() {
        // 多语言样本只要求“能识别到核心语义”，不要求逐词翻译
        let cases: &[(&str, &str)] = &[
            ("es", "Prohibido enlaces y anuncios, máximo 100 caracteres"),
            ("fr", "Liens interdits et publicité interdite, 100 caractères maximum"),
            ("de", "Links verboten, Werbung verboten, höchstens 100 Zeichen"),
            ("pt", "Links proibidos e propaganda proibida, máximo 100 caracteres"),
            ("it", "Link vietati e pubblicità vietata, massimo 100 caratteri"),
            ("vi", "Cấm liên kết, cấm quảng cáo, tối đa 100 ký tự"),
            ("tr", "Bağlantı yasak, reklam yasak, en fazla 100 karakter"),
            ("id", "Tautan dilarang, iklan dilarang, maksimal 100 karakter"),
        ];
        for (lang, text) in cases {
            let r = comp(text, &[]);
            assert!(r.no_links, "{lang}: links {text}");
            assert!(r.no_ads, "{lang}: ads {text}");
            assert_eq!(r.max_length, Some(100), "{lang}: length {text}");
        }
    }
    #[test]
    fn natural_chinese_sentences() {
        // 否定作用域：列举 + 否定谓词、后置否定、承前省略
        let r = comp("广告，链接，二维码都不允许", &[]);
        assert!(r.no_ads && r.no_links);
        let r = comp("广告和链接请私聊，群里不要发", &[]);
        assert!(r.no_ads && r.no_links);
        let r = comp("不要发图片，广告；图片可以发", &[]);
        assert!(r.no_ads && !r.no_images);
        let r = comp("可以发图片，但不要发广告", &[]);
        assert!(r.no_ads && !r.no_images);

        // 中文数字、模糊长度、每天频率、中文时间
        let r = comp("发消息别超过一百个字", &[]);
        assert_eq!(r.max_length, Some(100));
        let r = comp("消息别太长，言简意赅一点", &[]);
        assert_eq!(r.max_length, Some(200));
        let r = comp("每人每天最多发 5 条", &[]);
        assert_eq!(r.flood_limit, Some(5));
        assert_eq!(r.flood_window, 86400);
        let r = comp("每5分钟只能发10条，晚上十一点到早上七点不要发消息", &[]);
        assert_eq!(r.flood_limit, Some(10));
        assert_eq!(r.flood_window, 300);
        assert_eq!(r.quiet_start, Some(23 * 60));
        assert_eq!(r.quiet_end, Some(7 * 60));
        let r = comp("晚上11点后禁止发言，早上7点前可以", &[]);
        assert_eq!(r.quiet_start, Some(23 * 60));
        assert_eq!(r.quiet_end, Some(7 * 60));

        // 只发文字 + 禁止@全体成员
        let r = comp("只能发文字，不要@所有人", &[]);
        assert!(r.no_images && r.no_video && r.no_audio && r.no_files && r.no_everyone);
        assert!(check(&r, &ctx(12 * 60, &[], "text"), "hello @全体成员", None).is_err());
        assert!(check(&r, &ctx(12 * 60, &[], "text"), "hello @张三", None).is_ok());
        assert_eq!(r.max_mentions, None);

        // 话题禁词：自然语言描述聊什么
        let r = comp("本群只聊技术，不要聊游戏和股票，也别讨论彩票", &[]);
        assert!(r.banned_words.contains(&"游戏".to_string()));
        assert!(r.banned_words.contains(&"股票".to_string()));
        assert!(r.banned_words.contains(&"彩票".to_string()));
        assert!(check(&r, &ctx(12 * 60, &[], "text"), "今天股票怎么样", None).is_err());

        // 前缀：以 X 开头 / 开头加 X
        let r = comp("每条消息必须以[公告]开头", &[]);
        assert_eq!(r.require_prefix.as_deref(), Some("[公告]"));
        let r = comp("每条消息开头加[通知]", &[]);
        assert_eq!(r.require_prefix.as_deref(), Some("[通知]"));

        // 脏话/文明用语自然表达
        let r = comp("大家要友善，不要骂人", &[]);
        assert!(r.no_profanity);

        // 无法自动执行的自然语言不静默丢弃
        let r = comp("进群必须先自我介绍", &[]);
        assert!(r.notes.iter().any(|n| n.contains("进群必须先自我介绍")));
    }

    #[test]
    fn natural_english_sentences() {
        let r = comp("Don't post any links, images, or videos, keep messages under 200 characters, no more than 5 messages per minute, quiet from 11pm to 7am, and don't mention everyone.", &[]);
        assert!(r.no_links && r.no_images && r.no_video);
        assert!(!r.no_ads);
        assert_eq!(r.max_length, Some(200));
        assert_eq!(r.flood_limit, Some(5));
        assert_eq!(r.flood_window, 60);
        assert_eq!(r.quiet_start, Some(23 * 60));
        assert_eq!(r.quiet_end, Some(7 * 60));
        assert!(r.no_everyone);
        assert!(check(&r, &ctx(12 * 60, &[], "text"), "@everyone hi", None).is_err());

        let r = comp("No links, ads, images, profanity or all caps; messages must be short; one message per day maximum", &[]);
        assert!(r.no_links && r.no_ads && r.no_images && r.no_profanity && r.no_caps);
        assert_eq!(r.max_length, Some(200));

        let r = comp("Please talk about games only; no talking about politics or stocks", &[]);
        assert!(r.banned_words.contains(&"politics".to_string()));
        assert!(r.banned_words.contains(&"stocks".to_string()));
    }

    #[test]
    fn natural_multilingual_sentences() {
        let es = comp("Por favor, no enviéis enlaces ni anuncios, y mantened los mensajes por debajo de 120 caracteres.", &[]);
        assert!(es.no_links && es.no_ads);
        assert_eq!(es.max_length, Some(120));

        let fr = comp("Merci de ne pas partager de liens, de publicités ou d'images; les messages doivent faire moins de 100 caractères.", &[]);
        assert!(fr.no_links && fr.no_ads && fr.no_images);
        assert_eq!(fr.max_length, Some(100));

        let de = comp("Bitte keine Links, Bilder oder Werbung posten und maximal 150 Zeichen pro Nachricht.", &[]);
        assert!(de.no_links && de.no_images && de.no_ads);
        assert_eq!(de.max_length, Some(150));

        let ja = comp("リンクや広告、画像の投稿は禁止です。メッセージは100文字以内でお願いします。", &[]);
        assert!(ja.no_links && ja.no_ads && ja.no_images);
        assert_eq!(ja.max_length, Some(100));

        let ko = comp("링크나 광고는 올리지 마세요. 메시지는 100자 이내로 부탁드립니다.", &[]);
        assert!(ko.no_links && ko.no_ads);
        assert_eq!(ko.max_length, Some(100));

        let ru = comp("Пожалуйста, без ссылок и рекламы. Сообщения не длиннее 100 символов.", &[]);
        assert!(ru.no_links && ru.no_ads);
        assert_eq!(ru.max_length, Some(100));

        let vi = comp("Vui lòng không gửi liên kết, quảng cáo hoặc hình ảnh. Tin nhắn tối đa 100 ký tự.", &[]);
        assert!(vi.no_links && vi.no_ads && vi.no_images);
        assert_eq!(vi.max_length, Some(100));

        let tr = comp("Lütfen link, reklam veya resim göndermeyin. Mesajlar en fazla 100 karakter olsun.", &[]);
        assert!(tr.no_links && tr.no_ads && tr.no_images);
        assert_eq!(tr.max_length, Some(100));

        let id = comp("Tolong jangan kirim tautan, iklan, atau gambar. Pesan maksimal 100 karakter.", &[]);
        assert!(id.no_links && id.no_ads && id.no_images);
        assert_eq!(id.max_length, Some(100));
    }

}
