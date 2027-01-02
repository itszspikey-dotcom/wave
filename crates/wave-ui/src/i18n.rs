//! Display-only localization. English remains the fallback for unsupported
//! languages. Do not translate IDs, persisted names, or driver messages here.
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    English = 0,
    Korean = 1,
}

impl Language {
    pub fn from_code(code: &str) -> Self {
        let primary = code.trim().split(['-', '_']).next().unwrap_or_default();
        if primary.eq_ignore_ascii_case("ko") {
            Self::Korean
        } else {
            Self::English
        }
    }
}

fn argument(args: impl IntoIterator<Item = String>) -> Option<Language> {
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--lang" {
            return args
                .next()
                .filter(|v| !v.starts_with('-'))
                .map(|v| Language::from_code(&v));
        }
        if let Some(value) = arg.strip_prefix("--lang=") {
            return Some(Language::from_code(value));
        }
    }
    None
}

static CLI: AtomicU8 = AtomicU8::new(Language::English as u8);
static CURRENT: AtomicU8 = AtomicU8::new(Language::English as u8);

pub fn initialize(args: impl IntoIterator<Item = String>) {
    let chosen = argument(args).unwrap_or(Language::English) as u8;
    CLI.store(chosen, Ordering::Relaxed);
    CURRENT.store(chosen, Ordering::Relaxed);
}

fn resolve(look: Option<&str>, cli: Language) -> Language {
    look.filter(|code| !code.trim().is_empty())
        .map(Language::from_code)
        .unwrap_or(cli)
}

pub fn follow_look(code: Option<&str>) {
    let cli = if CLI.load(Ordering::Relaxed) == Language::Korean as u8 {
        Language::Korean
    } else {
        Language::English
    };
    CURRENT.store(resolve(code, cli) as u8, Ordering::Relaxed);
}

pub fn is_korean() -> bool {
    CURRENT.load(Ordering::Relaxed) == Language::Korean as u8
}

pub fn tr(text: &str) -> &str {
    translate(
        if is_korean() {
            Language::Korean
        } else {
            Language::English
        },
        text,
    )
}

pub fn layer_label(text: &str) -> &str {
    if text == "Wave" && is_korean() {
        "파동"
    } else {
        tr(text)
    }
}

/// Translates known first-party diagnostic wrappers while keeping opaque OS,
/// driver and provider details byte-for-byte intact. Never use this for logic.
pub fn diagnostic(text: &str) -> String {
    diagnostic_for(
        if is_korean() {
            Language::Korean
        } else {
            Language::English
        },
        text,
    )
}

fn diagnostic_for(language: Language, text: &str) -> String {
    if language == Language::English {
        return text.to_owned();
    }
    diagnostic_inner(text, 0)
}

fn diagnostic_inner(text: &str, depth: u8) -> String {
    if depth >= 8 {
        return text.to_owned();
    }
    const EXACT: &[&str] = &[
        "LOCALAPPDATA is not set",
        "SystemRoot is not set",
        "use a JPG or PNG picture",
        "An older startup task still starts Wave as administrator. Turn Start with Windows off and on again in Settings to replace it.",
        "the old startup task could not be removed",
        "OpenRGB sent something unexpected",
        "OpenRGB closed the connection",
        "OpenRGB sent a short packet",
        "winget did not finish the install",
        "not an OpenRGB device",
        "OpenRGB no longer has this device",
        "OpenRGB's device list changed",
        "not a USB device",
        "device is gone; scan again",
        "Connected. Switch its devices on in Devices.",
        "Starting OpenRGB…",
        "OpenRGB is open without its server. Quit it and switch this on again, or press Start Server in its SDK Server tab.",
        "OpenRGB was not found. Choose OpenRGB.exe, or get it from openrgb.org.",
        "the AI did not send back an effect; try wording it differently",
        "the AI took too long to answer",
        "Claude Code is not installed on this PC",
        "add your Gemini key first",
        "Gemini gave no answer",
        "Gemini sent an unreadable answer",
        "that does not look like a key; copy it again from Google AI Studio",
        "Windows could not encrypt the key",
        "Key saved on this PC, encrypted.",
        "Copy your key first, then click Paste key.",
        "Key removed.",
    ];
    if EXACT.contains(&text) {
        return translate(Language::Korean, text).to_owned();
    }
    // Wrapper messages are emitted by our source; keep the detail after the
    // prefix, translating again only if it is another known first-party wrapper.
    const PREFIXES: &[(&str, &str)] = &[
        ("Start with Windows: ", "Windows 시작 시 실행: "),
        ("autostart: ", "자동 시작: "),
        ("photo: ", "사진: "),
        ("studio: ", "스튜디오: "),
        ("layout: ", "배치: "),
        ("devices: ", "장치: "),
        ("effect: ", "효과: "),
        ("Claude: ", "Claude: "),
        ("Gemini: ", "Gemini: "),
        ("create config dir: ", "설정 폴더 만들기: "),
        ("serialize layouts: ", "배치 데이터 직렬화: "),
        ("write layouts.json: ", "layouts.json 쓰기: "),
        ("OpenRGB is not answering: ", "OpenRGB가 응답하지 않음: "),
        ("OpenRGB connection: ", "OpenRGB 연결: "),
        ("could not start OpenRGB: ", "OpenRGB를 시작할 수 없음: "),
        ("winget could not be run: ", "winget을 실행할 수 없음: "),
        ("failed to spawn writer: ", "쓰기 작업을 시작하지 못함: "),
        ("current_exe: ", "현재 실행 파일 경로 확인: "),
        ("schtasks: ", "schtasks: "),
        ("powershell: ", "PowerShell: "),
    ];
    for &(en, ko) in PREFIXES {
        if let Some(detail) = text.strip_prefix(en) {
            return format!("{ko}{}", diagnostic_inner(detail, depth + 1));
        }
    }
    // Device names and combined error lists may contain punctuation themselves;
    // leave the complete original list untouched. Each device's own reason is
    // localized separately in its card.
    if let Some(list) = text.strip_prefix("skipped ") {
        return format!("건너뛴 장치: {list}");
    }
    for (en, ko) in [
        (
            "the startup entry could not be written (",
            "자동 시작 항목을 기록할 수 없음 (",
        ),
        (
            "the startup entry could not be removed (",
            "자동 시작 항목을 제거할 수 없음 (",
        ),
        (
            "HidD_SetFeature failed (err ",
            "HidD_SetFeature 실패 (오류 ",
        ),
        (
            "HidD_GetFeature failed (err ",
            "HidD_GetFeature 실패 (오류 ",
        ),
        (
            "HidD_SetOutputReport failed (err ",
            "HidD_SetOutputReport 실패 (오류 ",
        ),
        ("ReadFile failed (err ", "ReadFile 실패 (오류 "),
        ("WriteFile failed (err ", "WriteFile 실패 (오류 "),
    ] {
        if let Some(code) = text
            .strip_prefix(en)
            .and_then(|rest| rest.strip_suffix(')'))
        {
            return format!("{ko}{code})");
        }
    }
    if let Some(device) = text
        .strip_prefix("device ")
        .and_then(|rest| rest.strip_suffix(" missing from layout"))
    {
        return format!("장치 {device}가 배치에 없음");
    }
    text.to_owned()
}

fn numbered_suffix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let suffix = text.strip_prefix(prefix)?;
    (!suffix.is_empty() && suffix.bytes().all(|ch| ch.is_ascii_digit())).then_some(suffix)
}

/// Display only: internal channel keys continue to use the original name.
pub fn channel_label(name: &str) -> String {
    channel_label_for(
        if is_korean() {
            Language::Korean
        } else {
            Language::English
        },
        name,
    )
}

fn channel_label_for(language: Language, name: &str) -> String {
    if language == Language::Korean {
        if let Some(number) = numbered_suffix(name, "Channel ") {
            return format!("채널 {number}");
        }
        if name == "LEDs" {
            return "LED".to_owned();
        }
    }
    name.to_owned()
}

/// The generic manually-added controller has a fixed model identifier; only
/// its rendered name changes. Real device and vendor names remain untouched.
pub fn controller_label(name: &str, manual: bool) -> String {
    if manual && is_korean() {
        if let Some(number) = numbered_suffix(name, "Other controller #") {
            return format!("기타 컨트롤러 #{number}");
        }
    }
    name.to_owned()
}

/// Chooses a localized default name for a new preset without overwriting an
/// existing preset. The name is stored once and is not changed on locale switches.
pub fn next_preset_name(start: usize, taken: impl Fn(&str) -> bool) -> String {
    next_preset_name_for(
        if is_korean() {
            Language::Korean
        } else {
            Language::English
        },
        start,
        taken,
    )
}

fn next_preset_name_for(language: Language, start: usize, taken: impl Fn(&str) -> bool) -> String {
    let mut n = start.max(1);
    loop {
        let name = if language == Language::Korean {
            format!("사전 설정 {n}")
        } else {
            format!("Preset {n}")
        };
        if !taken(&name) {
            return name;
        }
        // Existing names are a finite collection, not every possible usize.
        n = n.wrapping_add(1).max(1);
    }
}

pub fn translate(language: Language, text: &str) -> &str {
    if language == Language::English {
        return text;
    }
    match text {
        "+ Add" => "+ 추가",
        "+ Add channel" => "+ 채널 추가",
        "+ Add controller" => "+ 컨트롤러 추가",
        "+ Custom strip" => "+ 사용자 지정 스트립",
        "+ New" => "+ 새로 만들기",
        "+ New effect" => "+ 새 효과",
        "1 LED" => "LED 1개",
        "60 samples" => "샘플 60개",
        "A colour that slowly fades in and out" => "서서히 밝아졌다 어두워지는 색상",
        "A few spots that appear here and there, like radar contacts" => "레이더 표적처럼 여기저기 나타나는 점",
        "A streak of light that crosses your PC" => "PC 전체를 가로지르는 빛줄기",
        "ADD SOMETHING" => "요소 추가",
        "ADD SOMETHING TO BEGIN" => "요소를 추가하여 시작하세요",
        "Active effect" => "실행 중인 효과",
        "Add PC photo" => "PC 사진 추가",
        "Add a Radar for this to work." => "이 기능을 사용하려면 레이더를 추가하세요.",
        "Add them in the order they are connected. Not sure? Press Flash and look. The LED count can be changed afterwards." => "연결된 순서대로 추가하세요. 확실하지 않다면 점멸을 눌러 확인하세요. LED 수는 나중에 변경할 수 있습니다.",
        "Add them in the order they are connected. The LED count can be changed afterwards." => "연결된 순서대로 추가하세요. LED 수는 나중에 변경할 수 있습니다.",
        "Airy frosted light palette (switch off for Dark Graphite)" => "밝고 서리가 낀 듯한 색상 (끄면 어두운 그래파이트 테마)",
        "All" => "전체",
        "An arm that sweeps round, like a radar screen" => "레이더 화면처럼 회전하는 빛줄기",
        "Aurora" => "오로라",
        "Auto arrange" => "자동 배치",
        "Auto-resume last effect" => "마지막 효과 자동 재개",
        "Automatically restart your last running effect when Wave opens" => "Wave가 시작될 때 마지막으로 실행한 효과를 자동으로 다시 실행",
        "Back" => "뒤로",
        "Background" => "배경",
        "Bands of light that roll across your PC" => "PC 전체를 가로지르는 빛의 띠",
        "Bounce at the edges: Off" => "가장자리에서 튕기기: 꺼짐",
        "Bounce at the edges: On" => "가장자리에서 튕기기: 켜짐",
        "Breathing" => "숨쉬기",
        "Bri" => "밝기",
        "Brightness" => "밝기",
        "Bring forward" => "앞으로 가져오기",
        "Buffer output" => "버퍼 출력",
        "Buffer preview" => "버퍼 미리 보기",
        "COLOUR" => "색상",
        "Cancel" => "취소",
        "Center" => "중앙",
        "Change photo" => "사진 변경",
        "Channels with nothing added yet" => "아직 추가한 장치가 없는 채널",
        "Choose OpenRGB.exe" => "OpenRGB.exe 선택",
        "Christmas theme" => "크리스마스 테마",
        "Click again to delete" => "다시 클릭하여 삭제",
        "Click and type, for example: slow purple waves with white sparks" => "클릭한 후 입력하세요. 예: 흰색 불꽃을 곁들인 느린 보라색 파동",
        "Close" => "닫기",
        "Colour" => "색상",
        "Colour blend" => "색상 혼합",
        "Comet" => "혜성",
        "Continuous hue wave (native Rust)" => "연속적인 색상 파동 (네이티브 Rust)",
        "Controller" => "컨트롤러",
        "Cooler" => "쿨러",
        "Copy your key first, then click Paste key." => "먼저 키를 복사한 다음 키 붙여넣기를 클릭하세요.",
        "Custom strip" => "사용자 지정 스트립",
        "Cyberwave" => "사이버웨이브",
        "DIRECTION" => "방향",
        "Dark" => "어둡게",
        "Decaying glowing comet trail (native Rust)" => "점차 사라지는 빛나는 혜성 꼬리 (네이티브 Rust)",
        "Del" => "삭제",
        "Delete" => "삭제",
        "Describe your effect" => "원하는 효과 설명",
        "Description" => "설명",
        "Details" => "세부 정보",
        "Device" => "장치",
        "Devices" => "장치",
        "Diagonal spectrum sweep (native Rust)" => "대각선으로 이동하는 스펙트럼 (네이티브 Rust)",
        "Don't save" => "저장 안 함",
        "Don't see all your devices?" => "모든 장치가 표시되지 않나요?",
        "Done" => "완료",
        "Dots" => "점",
        "Down" => "아래",
        "Duplicate" => "복제",
        "EFFECTS" => "효과",
        "Effect render + sample" => "효과 렌더링 및 샘플링",
        "Effect time" => "효과 처리 시간",
        "Effects" => "효과",
        "Engine" => "엔진",
        "FAVORITES" => "즐겨찾기",
        "FRAME CAP" => "프레임 제한",
        "Failed" => "실패",
        "Fan" => "팬",
        "Favorites" => "즐겨찾기",
        "Fire" => "불꽃",
        "Flash" => "점멸",
        "Flip H" => "좌우 반전",
        "Flip V" => "상하 반전",
        "Flow" => "흐름",
        "Found by the radar: Off" => "레이더 탐지: 꺼짐",
        "Found by the radar: On" => "레이더 탐지: 켜짐",
        "Four-wave interference (native Rust)" => "네 가지 파동의 간섭 효과 (네이티브 Rust)",
        "Frame cap" => "프레임 제한",
        "Frame pacing & latency charts" => "프레임 간격 및 지연 시간 차트",
        "Frame rate" => "프레임 속도",
        "Frosty ice blue, fairy lights and falling snow; uses a little more CPU while Wave is open" => "얼음빛 파란색, 장식 조명과 내리는 눈을 표시합니다. Wave를 열어 두면 CPU를 조금 더 사용합니다.",
        "Gamma 2.2 correction" => "감마 2.2 보정",
        "Get OpenRGB" => "OpenRGB 받기",
        "Glass" => "글래스",
        "Gradient" => "그라데이션",
        "Guided setup" => "단계별 설정",
        "HOW BIG EACH SPARK IS" => "불꽃 크기",
        "HOW BIG EACH TARGET IS" => "표적 크기",
        "HOW FAR APART THE RINGS ARE" => "링 간격",
        "HOW LONG THE TAIL IS" => "꼬리 길이",
        "HOW LONG THE TRAIL IS" => "잔상 길이",
        "HOW MANY" => "개수",
        "HOW OFTEN NEW ONES APPEAR" => "새 표적 생성 빈도",
        "HOW RANDOM" => "무작위 정도",
        "HOW SOFT IT IS" => "부드러움",
        "HOW WIDE EACH WAVE IS" => "파동 너비",
        "Hardware conflict scan" => "하드웨어 충돌 검사",
        "Hardware output" => "하드웨어 출력",
        "Hidden" => "숨김",
        "Idle" => "대기 중",
        "Inspector" => "세부 정보",
        "Install OpenRGB" => "OpenRGB 설치",
        "Installing OpenRGB…" => "OpenRGB 설치 중…",
        "It plays on your PC straight away. Then change anything you like." => "PC에서 바로 효과가 실행됩니다. 이후 원하는 대로 변경하세요.",
        "Keep editing" => "계속 편집",
        "Key removed." => "키가 제거되었습니다.",
        "Key saved on this PC, encrypted." => "이 PC에 키를 암호화하여 저장했습니다.",
        "Keyboard" => "키보드",
        "LAST EFFECT" => "마지막 효과",
        "LED slots" => "LED 슬롯",
        "LED strip" => "LED 스트립",
        "Last 60 samples" => "최근 60개 샘플",
        "Layered northern-lights curtains (native Rust)" => "겹겹이 펼쳐지는 오로라 (네이티브 Rust)",
        "Layout" => "배치",
        "Layout Bri" => "배치 밝기",
        "Layout canvas" => "배치 캔버스",
        "Layouts" => "배치 목록",
        "Left" => "왼쪽",
        "Left is solid and easiest to read; right shows your desktop" => "왼쪽은 불투명하여 읽기 쉽고, 오른쪽은 바탕 화면이 보입니다.",
        "Library & storage" => "라이브러리 및 저장소",
        "Light Liquid Glass theme" => "밝은 리퀴드 글래스 테마",
        "Lights devices your installed OpenRGB finds. Wave runs it in the background; some devices need it run as administrator" => "설치된 OpenRGB에서 찾은 장치에 조명을 적용합니다. Wave는 OpenRGB를 백그라운드에서 실행하며 일부 장치는 관리자 권한이 필요합니다.",
        "Little flashes, like twinkling stars" => "반짝이는 별처럼 작은 빛의 섬광",
        "Live 30 Hz monitor sync (28×20 bilinear, EMA)" => "실시간 30 Hz 모니터 동기화 (28×20 이중선형 보간, EMA)",
        "Live preview · drag · arrows nudge" => "실시간 미리 보기 · 드래그 · 방향키로 미세 조정",
        "Low CPU mode" => "CPU 사용량 절약 모드",
        "Lower an LED count or remove something to make room." => "LED 수를 줄이거나 구성 요소를 제거해 공간을 확보하세요.",
        "MY EFFECTS" => "내 효과",
        "Made in Studio" => "스튜디오에서 제작됨",
        "Magenta/cyan synthwave scan (native Rust)" => "마젠타·시안 신스웨이브 스캔 (네이티브 Rust)",
        "Make it" => "만들기",
        "Mapped" => "매핑됨",
        "Matrix" => "매트릭스",
        "Memory" => "메모리",
        "Meteor" => "유성",
        "Missing a device?" => "연결된 장치가 보이지 않나요?",
        "Motherboard" => "메인보드",
        "Mouse" => "마우스",
        "NOW PLAYING" => "실행 중인 효과",
        "Native" => "내장",
        "Needs a free key from aistudio.google.com: copy it, then Paste key." => "aistudio.google.com에서 발급한 무료 키가 필요합니다. 복사한 후 키 붙여넣기를 선택하세요.",
        "No Component Selected" => "선택한 구성 요소 없음",
        "No conflicting RGB apps detected" => "충돌하는 RGB 앱이 감지되지 않음",
        "No driver" => "드라이버 없음",
        "No lighting devices found. Connect one and press Rescan." => "조명 장치를 찾을 수 없습니다. 장치를 연결한 후 다시 검색을 누르세요.",
        "No matching effects" => "일치하는 효과 없음",
        "None" => "없음",
        "Not now" => "나중에",
        "Not played yet" => "아직 재생하지 않음",
        "Nothing played yet" => "아직 실행한 효과 없음",
        "Nothing playing" => "재생 중인 효과 없음",
        "ORDER" => "순서",
        "Off" => "꺼짐",
        "On" => "켜짐",
        "On the canvas, drag across where it is." => "캔버스의 해당 위치를 가로질러 드래그하세요.",
        "On the canvas, drag from its centre out to its edge." => "캔버스에서 중앙부터 가장자리까지 드래그하세요.",
        "On the canvas, drag from the green end to the other end." => "캔버스에서 초록색 끝부터 반대쪽 끝까지 드래그하세요.",
        "On your PC" => "PC에서 재생 중",
        "One colour over everything" => "전체를 하나의 색으로 채우기",
        "Online" => "온라인",
        "Open Wave" => "Wave 열기",
        "Open openrgb.org" => "openrgb.org 열기",
        "OpenRGB is already on. Open OpenRGB itself: if the device is not there either, it is not supported yet. Some devices need it run as administrator." => "OpenRGB가 이미 켜져 있습니다. OpenRGB에서 장치를 확인하세요. 여기에도 장치가 없으면 아직 지원되지 않는 것입니다. 일부 장치는 OpenRGB를 관리자 권한으로 실행해야 합니다.",
        "OpenRGB is not installed" => "OpenRGB가 설치되지 않음",
        "OpenRGB was not installed" => "OpenRGB를 설치하지 못함",
        "Or pick a look to start from" => "또는 시작할 디자인 선택",
        "Other controller" => "기타 컨트롤러",
        "Own trail colour: Off" => "꼬리 색상 지정: 꺼짐",
        "Own trail colour: On" => "꼬리 색상 지정: 켜짐",
        "Paste key" => "키 붙여넣기",
        "Paused while another RGB app is open" => "다른 RGB 앱이 실행 중이므로 일시 중지됨",
        "Perceptual lookup-table correction for richer WS2812 colors (zero float overhead)" => "더 풍부한 WS2812 색상을 위한 지각 기반 조회 테이블 보정 (부동소수점 연산 부담 없음)",
        "Performance" => "성능",
        "Ping-pong bar with soft falloff (native Rust)" => "부드럽게 사라지는 왕복 빛줄기 (네이티브 Rust)",
        "Plasma" => "플라즈마",
        "Press Flash to make something blink and see which one it is." => "점멸을 눌러 장치를 깜빡이게 하여 어느 장치인지 확인하세요.",
        "Preview" => "미리 보기",
        "Procedural flickering flame (native Rust)" => "절차적으로 생성되는 깜빡이는 불꽃 (네이티브 Rust)",
        "Publisher" => "게시자",
        "Quick solid" => "빠른 단색 설정",
        "Quit" => "종료",
        "Radar" => "레이더",
        "Rainbow" => "무지개",
        "Ready" => "준비됨",
        "Remove" => "제거",
        "Remove controller" => "컨트롤러 제거",
        "Remove last channel" => "마지막 채널 제거",
        "Remove my key" => "내 키 제거",
        "Remove photo" => "사진 제거",
        "Remove this" => "이 요소 제거",
        "Rescan" => "다시 검색",
        "Resume" => "재개",
        "Reverse" => "역순",
        "Right" => "오른쪽",
        "Ring" => "링",
        "Rings that spread from the middle, like a sonar ping" => "소나 신호처럼 중앙에서 퍼져 나가는 링",
        "Rot" => "회전",
        "Rot 90°" => "90° 회전",
        "Rotating cyan/violet/rose gradient (native Rust)" => "시안·보라·장미색이 순환하는 그라데이션 (네이티브 Rust)",
        "Run an effect for live preview · drag · arrows nudge" => "효과를 실행해 실시간으로 미리 보기 · 드래그 · 방향키로 미세 조정",
        "Run effect" => "효과 실행",
        "Running" => "실행 중",
        "Runtime details" => "실행 정보",
        "SECOND COLOUR" => "두 번째 색상",
        "SHAPE" => "모양",
        "SIZE" => "크기",
        "SOLID" => "단색",
        "SPEED" => "속도",
        "Save" => "저장",
        "Save & apply" => "저장 및 적용",
        "Save them" => "저장",
        "Saved" => "저장됨",
        "Scanner" => "스캐너",
        "Screen Ambience" => "화면 연동 조명",
        "Search effects, publisher or ID" => "효과, 게시자 또는 ID 검색",
        "Search fans, strips, brands..." => "팬, LED 스트립, 브랜드 검색…",
        "See-through window" => "창 투명도",
        "Select an effect" => "효과를 선택하세요",
        "Send back" => "뒤로 보내기",
        "Settings" => "설정",
        "Shape" => "모양",
        "Show on my PC" => "내 PC에서 표시",
        "Shown" => "표시",
        "Skip" => "건너뛰기",
        "Smooth hue-shifting pulse (native Rust)" => "부드럽게 색이 변하며 맥동하는 효과 (네이티브 Rust)",
        "Snap: Off" => "격자 맞춤: 꺼짐",
        "Solid Color" => "단색",
        "Solid colour" => "단색",
        "Sonar" => "소나",
        "Source" => "소스",
        "Sparks" => "불꽃",
        "Star effects in Wave to pin them here." => "Wave에서 별표를 표시한 효과가 여기에 고정됩니다.",
        "Starlight" => "별빛",
        "Start hidden at sign-in, without administrator rights" => "관리자 권한 없이 로그인 시 숨김 상태로 시작",
        "Start with Windows" => "Windows 시작 시 실행",
        "Status" => "상태",
        "Still missing a device?" => "여전히 장치가 보이지 않나요?",
        "Stop" => "중지",
        "Stop effect" => "효과 중지",
        "Strength (left is white)" => "강도 (왼쪽은 흰색)",
        "Studio" => "스튜디오",
        "TRAIL COLOUR" => "꼬리 색상",
        "Target FPS" => "목표 FPS",
        "Target frame cap" => "목표 프레임 제한",
        "Targets" => "표적",
        "Thinking…" => "생각 중…",
        "This can take a minute. Answer Windows if it asks for permission." => "잠시 걸릴 수 있습니다. Windows에서 권한을 요청하면 응답하세요.",
        "This is your effect spread across the whole PC. Click the name to rename it." => "PC 전체에 적용되는 효과입니다. 이름을 클릭하여 변경하세요.",
        "Total LED slots" => "전체 LED 슬롯",
        "Triangles" => "삼각형",
        "Twinkling stars on deep blue (native Rust)" => "짙은 파란색 바탕에 반짝이는 별 (네이티브 Rust)",
        "Two colours that slide into each other" => "두 색이 서로 섞이며 이동",
        "Uniform fill across all channels" => "모든 채널을 하나의 색으로 채우기",
        "Unsaved" => "저장 안 됨",
        "Up" => "위",
        "Updates RAM and graphics card lighting half as often; fast effects look less smooth" => "RAM과 그래픽 카드 조명 갱신 빈도를 절반으로 줄입니다. 빠른 효과가 덜 부드러울 수 있습니다.",
        "Use OpenRGB" => "OpenRGB 사용",
        "Use OpenRGB for more devices" => "OpenRGB로 더 많은 장치 사용",
        "Uses the Claude Code on this PC and counts towards your plan's limits." => "이 PC의 Claude Code를 사용하며 요금제 사용 한도에 포함됩니다.",
        "WHAT'S IN THIS EFFECT (TOP IS IN FRONT)" => "효과 구성 (위쪽 레이어가 앞에 표시됨)",
        "Wave CPU · measuring…" => "Wave CPU · 측정 중…",
        "Wave can install it with winget, Windows' package manager. Windows may ask for permission. Installing accepts winget's source terms." => "Wave는 Windows 패키지 관리자인 winget으로 설치할 수 있습니다. Windows에서 권한을 요청할 수 있습니다. 설치하면 winget 소스 이용 약관에 동의하게 됩니다.",
        "Wave finds the controllers it can light by itself. One added here can be planned in Layout, but it does not light up yet." => "Wave가 직접 조명을 제어할 수 있는 컨트롤러를 찾습니다. 여기에 추가한 장치는 배치에서 구성할 수 있지만 아직 조명을 켤 수 없습니다.",
        "Wave memory · measuring…" => "Wave 메모리 · 측정 중…",
        "Wave supports only a few devices by itself. For the rest it can use OpenRGB, a free open-source app, as a bridge." => "Wave는 일부 장치만 직접 지원합니다. 나머지 장치에는 무료 오픈소스 앱인 OpenRGB를 연결 도구로 사용할 수 있습니다.",
        "You" => "사용자",
        "Wave RGB · idle" => "Wave RGB · 대기 중",
        "Config path: %LOCALAPPDATA%\\WaveOpen\\state.json & layouts.json" => "설정 경로: %LOCALAPPDATA%\\WaveOpen\\state.json 및 layouts.json",
        "Connected. Switch its devices on in Devices." => "연결됨. 장치 화면에서 해당 장치를 켜세요.",
        "Starting OpenRGB…" => "OpenRGB 시작 중…",
        "OpenRGB is open without its server. Quit it and switch this on again, or press Start Server in its SDK Server tab." => "OpenRGB가 서버를 실행하지 않은 상태로 열려 있습니다. OpenRGB를 종료한 후 다시 켜거나 SDK Server 탭에서 Start Server를 누르세요.",
        "OpenRGB was not found. Choose OpenRGB.exe, or get it from openrgb.org." => "OpenRGB를 찾을 수 없습니다. OpenRGB.exe를 선택하거나 openrgb.org에서 다운로드하세요.",
        "Waiting for window handle..." => "창 핸들을 기다리는 중…",
        "WGC Session (screenshot-safe)" => "WGC 세션 (스크린샷 보호)",
        "DXGI Affinity (excluded from capture)" => "DXGI Affinity (캡처에서 제외됨)",
        "Initializing" => "초기화 중",
        "Unsupported on this OS" => "이 운영체제에서 지원하지 않음",
        "the AI did not send back an effect; try wording it differently" => "AI가 효과를 반환하지 않았습니다. 설명을 바꿔서 다시 시도하세요.",
        "the AI took too long to answer" => "AI 응답 시간이 너무 길어 작업을 중단했습니다.",
        "Claude Code is not installed on this PC" => "이 PC에 Claude Code가 설치되지 않았습니다.",
        "add your Gemini key first" => "먼저 Gemini 키를 추가하세요.",
        "Gemini gave no answer" => "Gemini가 응답을 반환하지 않았습니다.",
        "Gemini sent an unreadable answer" => "Gemini가 읽을 수 없는 응답을 반환했습니다.",
        "that does not look like a key; copy it again from Google AI Studio" => "올바른 키가 아닌 것 같습니다. Google AI Studio에서 다시 복사하세요.",
        "Windows could not encrypt the key" => "Windows에서 키를 암호화하지 못했습니다.",
        "LEDs" => "LED 수",
        "Line" => "선형",
        "Grid" => "격자",
        "Ocean" => "바다",
        "Blue water with bright waves" => "밝은 파도가 이는 파란 바다",
        "Starry night" => "별이 빛나는 밤",
        "Twinkling stars on deep blue" => "짙은 파란색 바탕에 반짝이는 별",
        "Fire comet" => "불꽃 혜성",
        "An orange streak over glowing red" => "빛나는 붉은색 위를 가로지르는 주황색 빛줄기",
        "Calm breathing" => "잔잔한 숨쉬기",
        "Purple that gently swells" => "부드럽게 밝아지는 보라색",
        "Submarine radar" => "잠수함 레이더",
        "A sweeping arm that finds targets" => "표적을 탐지하며 회전하는 빛줄기",
        "Christmas" => "크리스마스",
        "Red and green with snowy sparkles" => "눈처럼 반짝이는 빨간색과 초록색",
        "Plain colour" => "기본 단색",
        "Start simple and add your own" => "간단한 단색에서 시작하여 원하는 요소를 추가하세요.",
        "LOCALAPPDATA is not set" => "LOCALAPPDATA 환경 변수가 설정되지 않았습니다.",
        "SystemRoot is not set" => "SystemRoot 환경 변수가 설정되지 않았습니다.",
        "use a JPG or PNG picture" => "JPG 또는 PNG 사진을 사용하세요.",
        "An older startup task still starts Wave as administrator. Turn Start with Windows off and on again in Settings to replace it." => "이전 자동 시작 작업이 여전히 Wave를 관리자 권한으로 실행합니다. 설정에서 Windows 시작 시 실행 옵션을 껐다가 다시 켜서 교체하세요.",
        "the old startup task could not be removed" => "이전 자동 시작 작업을 제거할 수 없습니다.",
        "OpenRGB sent something unexpected" => "OpenRGB에서 예상하지 못한 데이터를 보냈습니다.",
        "OpenRGB closed the connection" => "OpenRGB가 연결을 종료했습니다.",
        "OpenRGB sent a short packet" => "OpenRGB에서 너무 짧은 패킷을 보냈습니다.",
        "winget did not finish the install" => "winget이 설치를 완료하지 못했습니다.",
        "not an OpenRGB device" => "OpenRGB 장치가 아닙니다.",
        "OpenRGB no longer has this device" => "OpenRGB에서 이 장치를 더 이상 찾을 수 없습니다.",
        "OpenRGB's device list changed" => "OpenRGB의 장치 목록이 변경되었습니다.",
        "not a USB device" => "USB 장치가 아닙니다.",
        "device is gone; scan again" => "장치 연결이 끊어졌습니다. 다시 검색하세요.",
        "Added by you · no driver yet" => "직접 추가함 · 아직 드라이버 없음",
        "Native Rust effect" => "네이티브 Rust 효과",
        "Auto" => "자동 배치",
        "Guided" => "단계별 설정",
        "Default" => "기본 배치",
        "AI effect" => "AI 효과",
        _ => text,
    }
}

// Rust's format! requires a literal. Keep both templates compile-checked and
// preserve the original format arguments in both languages.
macro_rules! localized_format {
    ($en:literal, $ko:literal $(, $arg:expr)* $(,)?) => {{
        if crate::i18n::is_korean() { format!($ko $(, $arg)*) } else { format!($en $(, $arg)*) }
    }};
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn language_resolution_preserves_english_fallback() {
        for code in ["ko", "ko-KR", "KO_kr", " ko-KR "] {
            assert_eq!(Language::from_code(code), Language::Korean);
        }
        for code in ["", "en", "en-US", "ru", "system"] {
            assert_eq!(Language::from_code(code), Language::English);
        }
        let args = |a: &[&str]| argument(a.iter().map(|s| s.to_string()));
        assert_eq!(
            args(&["wave", "--theme", "light", "--lang", "ko-KR"]),
            Some(Language::Korean)
        );
        assert_eq!(args(&["wave", "--lang=ko-KR"]), Some(Language::Korean));
        assert_eq!(args(&["wave", "--lang", "--hidden"]), None);
        assert_eq!(resolve(Some("en-US"), Language::Korean), Language::English);
        assert_eq!(resolve(Some("ko-KR"), Language::English), Language::Korean);
        assert_eq!(resolve(None, Language::Korean), Language::Korean);
    }
    #[test]
    fn localized_format_keeps_values_and_evaluates_once() {
        let name = "test";
        let count = 2;
        let mut evaluated = 0;
        initialize(["wave".to_owned(), "--lang=ko".to_owned()]);
        let korean = localized_format!("{name} {count}, {:.1}", "{name} {count}개, {:.1}", {
            evaluated += 1;
            1.25
        });
        assert_eq!(korean, "test 2개, 1.2");
        assert_eq!(evaluated, 1);
        assert_eq!(layer_label("Wave"), "파동");
        assert_eq!(channel_label("Channel 6"), "채널 6");
        assert_eq!(
            diagnostic("devices: HidD_SetFeature failed (err 87)"),
            "장치: HidD_SetFeature 실패 (오류 87)"
        );
        assert_eq!(next_preset_name(1, |_| false), "사전 설정 1");
        assert_eq!(
            controller_label("Other controller #3", true),
            "기타 컨트롤러 #3"
        );
        assert_eq!(
            controller_label("Other controller #3", false),
            "Other controller #3"
        );
        let n = 2;
        assert_eq!(
            localized_format!("My effect {n}", "내 효과 {n}"),
            "내 효과 2"
        );
        assert_eq!(tr("Wave"), "Wave");
        follow_look(Some("en-US"));
        assert_eq!(channel_label("Channel 6"), "Channel 6");
        assert_eq!(
            diagnostic("devices: HidD_SetFeature failed (err 87)"),
            "devices: HidD_SetFeature failed (err 87)"
        );
        assert_eq!(next_preset_name(1, |_| false), "Preset 1");
        assert_eq!(
            controller_label("Other controller #3", true),
            "Other controller #3"
        );
        assert_eq!(
            localized_format!("My effect {n}", "내 효과 {n}"),
            "My effect 2"
        );
        let english = localized_format!("{name} {count}, {:.1}", "{name} {count}개, {:.1}", {
            evaluated += 1;
            1.25
        });
        assert_eq!(english, "test 2, 1.2");
        assert_eq!(evaluated, 2);
        initialize(std::iter::empty());
    }
    #[test]
    fn unknown_text_is_preserved_in_both_languages() {
        for language in [Language::English, Language::Korean] {
            assert_eq!(
                translate(language, "user defined text"),
                "user defined text"
            );
        }
    }
    #[test]
    fn diagnostics_preserve_external_details_and_codes() {
        let example =
            "layout: write layouts.json: C:\\Wave\\state.json: access denied (os error 5)";
        assert_eq!(diagnostic_for(Language::English, example), example);
        assert_eq!(
            diagnostic_for(Language::Korean, example),
            "배치: layouts.json 쓰기: C:\\Wave\\state.json: access denied (os error 5)"
        );
        assert_eq!(
            diagnostic_for(Language::Korean, "devices: HidD_SetFeature failed (err 87)"),
            "장치: HidD_SetFeature 실패 (오류 87)"
        );
        assert_eq!(
            diagnostic_for(
                Language::Korean,
                "autostart: the startup entry could not be written (5)"
            ),
            "자동 시작: 자동 시작 항목을 기록할 수 없음 (5)"
        );
        assert_eq!(
            diagnostic_for(Language::Korean, "device usb:004a missing from layout"),
            "장치 usb:004a가 배치에 없음"
        );
        assert_eq!(
            diagnostic_for(Language::Korean, "Claude: the AI took too long to answer"),
            "Claude: AI 응답 시간이 너무 길어 작업을 중단했습니다."
        );
        assert_eq!(
            diagnostic_for(
                Language::Korean,
                "skipped Name: with punctuation; path: C:\\Wave"
            ),
            "건너뛴 장치: Name: with punctuation; path: C:\\Wave"
        );
        for unknown in [
            "Access denied (os error 5)",
            "Some device #2",
            "Custom error: value",
            "Save",
        ] {
            assert_eq!(diagnostic_for(Language::Korean, unknown), unknown);
        }
    }

    #[test]
    fn generated_channel_labels_do_not_change_arbitrary_names() {
        assert_eq!(channel_label_for(Language::Korean, "Channel 12"), "채널 12");
        assert_eq!(
            channel_label_for(Language::English, "Channel 12"),
            "Channel 12"
        );
        assert_eq!(channel_label_for(Language::Korean, "LEDs"), "LED");
        for name in [
            "Channel X",
            "Channel 1 (custom)",
            "My LED strip",
            "Channel ",
        ] {
            assert_eq!(channel_label_for(Language::Korean, name), name);
        }
    }

    #[test]
    fn new_preset_names_never_overwrite_an_existing_name() {
        let existing = ["Preset 2", "사전 설정 2", "사전 설정 3", "Preset 4"];
        let taken = |name: &str| existing.contains(&name);
        assert_eq!(
            next_preset_name_for(Language::English, 2, taken),
            "Preset 3"
        );
        assert_eq!(
            next_preset_name_for(Language::Korean, 2, taken),
            "사전 설정 4"
        );
    }

    #[test]
    fn fixed_strings_have_korean_and_keep_original_english() {
        for (en, ko) in [("Effects", "효과"), ("Settings", "설정"), ("On", "켜짐")] {
            assert_eq!(translate(Language::English, en), en);
            assert_eq!(translate(Language::Korean, en), ko);
        }
    }
}
