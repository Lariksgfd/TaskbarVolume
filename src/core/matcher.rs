use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskbarButtonQuery {
    pub automation_id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionDescriptor {
    pub id: usize,
    pub pid: u32,
    pub exe_path: String,
    pub exe_name: String,
    pub exe_stem: String,
    pub display_name: String,
    pub window_titles: Vec<String>,
}

const MIN_MATCH_SCORE: u32 = 40;

const APP_ALIASES: &[(&str, &[&str])] = &[
    ("chrome", &["google chrome", "chrome"]),
    ("msedge", &["microsoft edge", "edge", "msedge"]),
    ("firefox", &["mozilla firefox", "firefox"]),
    ("opera", &["opera", "opera gx", "opera internet browser"]),
    ("brave", &["brave", "brave browser"]),
    ("vivaldi", &["vivaldi"]),
    ("yandex", &["yandex", "yandex browser", "яндекс браузер", "яндекс"]),
    ("code", &["visual studio code", "vs code"]),
    ("windowsterminal", &["windows terminal", "terminal", "терминал"]),
    ("spotify", &["spotify", "spotify free", "spotify premium"]),
    ("telegram", &["telegram", "telegram desktop"]),
    ("discord", &["discord"]),
    ("steam", &["steam"]),
    ("steamwebhelper", &["steam"]),
    ("obs64", &["obs studio", "obs"]),
    ("obs32", &["obs studio", "obs"]),
    ("mpc-hc64", &["mpc-hc", "media player classic"]),
    ("mpc-hc", &["mpc-hc", "media player classic"]),
    ("vlc", &["vlc", "vlc media player"]),
    ("foobar2000", &["foobar2000"]),
    ("aimp", &["aimp"]),
    ("potplayermini64", &["potplayer"]),
    ("potplayermini", &["potplayer"]),
    ("explorer", &["проводник", "file explorer", "windows explorer"]),
];

/// Нормализует имя кнопки таскбара Win11/Win10, срезая счётчики уведомлений и суффиксы окон.
pub fn normalize_button_name(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if s.is_empty() {
        return s;
    }

    // Срезаем префикс вида "(3) " или "[12] " перед заголовком
    s = strip_leading_badge(&s).trim().to_string();

    loop {
        let stripped = strip_trailing_taskbar_suffix(&s).trim().to_string();
        if stripped == s || stripped.is_empty() {
            break;
        }
        s = stripped;
    }

    s
}

fn strip_leading_badge(s: &str) -> &str {
    for (open, close) in [('(', ')'), ('[', ']')] {
        if let Some(rest) = s.strip_prefix(open)
            && let Some(end) = rest.find(close)
        {
            let inside = rest[..end].trim();
            if !inside.is_empty() && inside.chars().all(|c| c.is_ascii_digit() || c == '+') {
                let after = rest[end + 1..].trim_start();
                if !after.is_empty() {
                    return after;
                }
            }
        }
    }
    s
}

fn strip_trailing_taskbar_suffix(s: &str) -> &str {
    for sep in [" - ", " — ", " – ", ", "] {
        if let Some((head, tail)) = s.rsplit_once(sep)
            && !head.trim().is_empty()
            && is_taskbar_window_suffix(tail.trim())
        {
            return head;
        }
    }

    // Суффикс "(2)" или "[2]" в самом конце имени кнопки
    if let Some(idx) = s.rfind(" (")
        && s.ends_with(')')
    {
        let inside = &s[idx + 2..s.len() - 1];
        if !inside.is_empty()
            && inside.chars().all(|c| c.is_ascii_digit())
            && !s[..idx].trim().is_empty()
        {
            return &s[..idx];
        }
    }
    if let Some(idx) = s.rfind(" [")
        && s.ends_with(']')
    {
        let inside = &s[idx + 2..s.len() - 1];
        if !inside.is_empty()
            && inside.chars().all(|c| c.is_ascii_digit())
            && !s[..idx].trim().is_empty()
        {
            return &s[..idx];
        }
    }

    s
}

fn is_taskbar_window_suffix(tail: &str) -> bool {
    let lower_ru = tail.to_lowercase();

    if matches!(
        lower_ru.as_str(),
        "pinned" | "закреплено" | "active" | "inactive"
    ) {
        return true;
    }

    let mut parts = lower_ru.split_whitespace();
    let Some(first) = parts.next() else {
        return false;
    };
    if !first.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    let rest: Vec<&str> = parts.collect();
    matches!(
        rest.as_slice(),
        ["окно"]
            | ["окна"]
            | ["окон"]
            | ["открытое", "окно"]
            | ["открытых", "окна"]
            | ["открытых", "окон"]
            | ["окно", "в", "работе"]
            | ["окна", "в", "работе"]
            | ["окон", "в", "работе"]
            | ["window"]
            | ["windows"]
            | ["running", "window"]
            | ["running", "windows"]
            | ["active", "window"]
            | ["active", "windows"]
    )
}

#[derive(Debug, Default)]
struct ParsedAppId {
    exe_path_lower: Option<String>,
    exe_stem_lower: Option<String>,
    uwp_package_prefix: Option<String>,
    tokens: Vec<String>,
}

fn parse_automation_id(automation_id: &str) -> ParsedAppId {
    let trimmed = automation_id.trim();
    let stripped = if trimmed
        .get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("appid:"))
    {
        trimmed[6..].trim()
    } else {
        trimmed
    };

    if stripped.is_empty() {
        return ParsedAppId::default();
    }

    let raw_lower = stripped.to_lowercase();
    let mut parsed = ParsedAppId::default();

    let looks_like_path =
        (raw_lower.contains('\\') || raw_lower.contains('/')) && raw_lower.ends_with(".exe");
    if looks_like_path {
        parsed.exe_path_lower = Some(raw_lower.replace('/', "\\"));
        if let Some(file_name) = raw_lower.rsplit(['\\', '/']).next() {
            let stem = file_name.strip_suffix(".exe").unwrap_or(file_name);
            if !stem.is_empty() {
                parsed.exe_stem_lower = Some(stem.to_string());
            }
        }
    } else if raw_lower.ends_with(".exe") && !raw_lower.contains(' ') {
        let stem = raw_lower.strip_suffix(".exe").unwrap_or(&raw_lower);
        if !stem.is_empty() {
            parsed.exe_stem_lower = Some(stem.to_string());
        }
    }

    if let Some((pkg, app_part)) = raw_lower.split_once('!') {
        let pkg_prefix = pkg.split('_').next().unwrap_or(pkg).trim();
        if pkg_prefix.len() >= 4 {
            parsed.uwp_package_prefix = Some(pkg_prefix.to_string());
        }
        if !app_part.is_empty() && parsed.exe_stem_lower.is_none() && app_part != "app" {
            parsed.exe_stem_lower = Some(app_part.to_string());
        }
    }

    for tok in raw_lower.split(['\\', '/', '!', '.', '_', '-', ' ', ':']) {
        let t = tok.trim();
        if is_useful_token(t) && !parsed.tokens.iter().any(|existing| existing == t) {
            parsed.tokens.push(t.to_string());
        }
    }

    parsed
}

fn is_useful_token(token: &str) -> bool {
    if token.len() < 3 {
        return false;
    }
    if matches!(
        token,
        "com"
            | "org"
            | "net"
            | "app"
            | "exe"
            | "win"
            | "x64"
            | "x86"
            | "bin"
            | "program"
            | "files"
            | "squirrel"
            | "desktop"
            | "windows"
            | "microsoft"
            | "application"
            | "client"
    ) {
        return false;
    }
    // Исключаем длинные hex-хэши AppUserModelId (например 308046B0AF4A39CB у Firefox)
    if token.len() >= 8 && token.chars().all(|c| c.is_ascii_hexdigit()) {
        return false;
    }
    true
}

/// Возвращает индексы (`SessionDescriptor::id`) всех аудиосессий, относящихся к кнопке панели задач.
/// Поддерживает мультипроцессные приложения (возвращает все сессии с совпавшим `exe_path`).
pub fn match_sessions(query: &TaskbarButtonQuery, sessions: &[SessionDescriptor]) -> Vec<usize> {
    if sessions.is_empty() {
        return Vec::new();
    }

    let appid = parse_automation_id(&query.automation_id);
    let norm_name = normalize_button_name(&query.name);
    let norm_name_lower = norm_name.to_lowercase();

    let mut scored: Vec<(usize, u32, &str)> = sessions
        .iter()
        .filter_map(|sess| {
            let score = score_session(&appid, &norm_name_lower, sess);
            (score >= MIN_MATCH_SCORE).then_some((sess.id, score, sess.exe_path.as_str()))
        })
        .collect();

    if scored.is_empty() {
        return Vec::new();
    }

    scored.sort_by_key(|b| std::cmp::Reverse(b.1));
    let best_score = scored[0].1;

    let mut matched_exes: HashSet<String> = HashSet::new();
    let mut matched_ids: HashSet<usize> = HashSet::new();

    for &(id, score, exe_path) in &scored {
        if score == best_score || score >= best_score.saturating_sub(10) && score >= 70 {
            matched_ids.insert(id);
            if !exe_path.is_empty() {
                matched_exes.insert(exe_path.to_lowercase());
            }
        }
    }

    // Подтягиваем все остальные неистёкшие сессии с тем же exe_path (мультипроцессные браузеры/Electron/игры)
    let mut result = Vec::new();
    for sess in sessions {
        let same_exe = !sess.exe_path.is_empty() && matched_exes.contains(&sess.exe_path.to_lowercase());
        if matched_ids.contains(&sess.id) || same_exe {
            result.push(sess.id);
        }
    }

    result
}

fn appid_has_explicit_identity(appid: &ParsedAppId) -> bool {
    appid.exe_path_lower.is_some()
        || appid.exe_stem_lower.is_some()
        || appid.uwp_package_prefix.is_some()
        || !appid.tokens.is_empty()
}

fn appid_matches_session(appid: &ParsedAppId, sess_path: &str, sess_stem: &str) -> bool {
    if let Some(ref app_path) = appid.exe_path_lower
        && !sess_path.is_empty()
        && app_path == sess_path
    {
        return true;
    }
    if let Some(ref app_stem) = appid.exe_stem_lower
        && !sess_stem.is_empty()
        && (app_stem == sess_stem || alias_matches(sess_stem, app_stem))
    {
        return true;
    }
    if let Some(ref pkg_prefix) = appid.uwp_package_prefix
        && !sess_path.is_empty()
        && sess_path.contains(pkg_prefix)
    {
        return true;
    }
    if !sess_stem.is_empty() {
        for tok in &appid.tokens {
            if tok == sess_stem || alias_matches(sess_stem, tok) {
                return true;
            }
        }
    }
    false
}

fn score_session(appid: &ParsedAppId, norm_name_lower: &str, sess: &SessionDescriptor) -> u32 {
    let sess_path = sess.exe_path.replace('/', "\\").to_lowercase();
    let sess_stem = sess.exe_stem.to_lowercase();
    let sess_display = clean_display_name(&sess.display_name).to_lowercase();

    // Если в AutomationId кнопки уже указан явный exe/uwp/токен приложения и он НЕ относится
    // к процессу этой аудиосессии — запрещаем ложный матч по подстроке вкладки браузера.
    if appid_has_explicit_identity(appid) && !appid_matches_session(appid, &sess_path, &sess_stem) {
        return 0;
    }

    let mut best = 0u32;

    if let Some(ref app_path) = appid.exe_path_lower
        && !sess_path.is_empty()
        && app_path == &sess_path
    {
        best = best.max(100);
    }

    if let Some(ref app_stem) = appid.exe_stem_lower
        && !sess_stem.is_empty()
        && app_stem == &sess_stem
    {
        best = best.max(92);
    }

    if let Some(ref pkg_prefix) = appid.uwp_package_prefix
        && !sess_path.is_empty()
        && sess_path.contains(pkg_prefix)
    {
        best = best.max(90);
    }

    // Сравнение нормализованного имени кнопки с заголовками видимых окон процесса
    if !norm_name_lower.is_empty() {
        for title in &sess.window_titles {
            let title_lower = title.trim().to_lowercase();
            if title_lower.is_empty() {
                continue;
            }
            if title_lower == norm_name_lower {
                best = best.max(88);
            } else if ends_with_app_segment(&title_lower, norm_name_lower)
                || ends_with_app_segment(norm_name_lower, &title_lower)
            {
                best = best.max(78);
            } else if norm_name_lower.len() >= 4
                && title_lower.len() >= 4
                && (title_lower.contains(norm_name_lower) || norm_name_lower.contains(&title_lower))
            {
                best = best.max(60);
            }
        }
    }

    // Токены из AutomationId (например, "discord" в "com.squirrel.Discord.Discord")
    if !sess_stem.is_empty() {
        for tok in &appid.tokens {
            if tok == &sess_stem {
                best = best.max(76);
            } else if alias_matches(&sess_stem, tok) {
                best = best.max(72);
            }
        }
    }

    // Алиасы между именем кнопки и exe_stem ("Google Chrome" <-> "chrome")
    if !norm_name_lower.is_empty() && !sess_stem.is_empty() {
        if norm_name_lower == sess_stem {
            best = best.max(75);
        } else if alias_matches(&sess_stem, norm_name_lower) {
            best = best.max(74);
        } else if let Some(tail) = last_title_segment(norm_name_lower)
            && (tail == sess_stem || alias_matches(&sess_stem, tail))
        {
            best = best.max(70);
        }
    }

    // Сравнение с DisplayName аудиосессии
    if !norm_name_lower.is_empty() && !sess_display.is_empty() {
        if norm_name_lower == sess_display {
            best = best.max(68);
        } else if norm_name_lower.len() >= 4
            && sess_display.len() >= 4
            && (sess_display.contains(norm_name_lower) || norm_name_lower.contains(&sess_display))
        {
            best = best.max(52);
        }
    }

    // Подстрока между именем кнопки и именем exe (длиной >= 4, чтобы не цеплять короткие совпадения)
    if norm_name_lower.len() >= 4
        && sess_stem.len() >= 4
        && (norm_name_lower.contains(&sess_stem) || sess_stem.contains(norm_name_lower))
    {
        best = best.max(48);
    }

    best
}

fn clean_display_name(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.starts_with('@') {
        ""
    } else {
        trimmed
    }
}

fn ends_with_app_segment(full_title: &str, segment: &str) -> bool {
    if segment.len() < 3 {
        return false;
    }
    for sep in [" - ", " — ", " – ", " | "] {
        if let Some((_, tail)) = full_title.rsplit_once(sep)
            && tail.trim() == segment
        {
            return true;
        }
    }
    false
}

fn last_title_segment(title: &str) -> Option<&str> {
    for sep in [" — ", " - ", " – "] {
        if let Some((_, tail)) = title.rsplit_once(sep) {
            let trimmed = tail.trim();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    None
}

fn alias_matches(exe_stem_lower: &str, candidate_lower: &str) -> bool {
    for &(stem, aliases) in APP_ALIASES {
        if exe_stem_lower == stem && aliases.contains(&candidate_lower) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(
        id: usize,
        pid: u32,
        exe_path: &str,
        display_name: &str,
        titles: &[&str],
    ) -> SessionDescriptor {
        let exe_name = exe_path
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or("")
            .to_string();
        let exe_stem = exe_name
            .strip_suffix(".exe")
            .or_else(|| exe_name.strip_suffix(".EXE"))
            .unwrap_or(&exe_name)
            .to_string();
        SessionDescriptor {
            id,
            pid,
            exe_path: exe_path.to_string(),
            exe_name,
            exe_stem,
            display_name: display_name.to_string(),
            window_titles: titles.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    #[test]
    fn normalizes_win11_taskbar_button_names() {
        assert_eq!(
            normalize_button_name("Google Chrome - 2 окна в работе"),
            "Google Chrome"
        );
        assert_eq!(
            normalize_button_name("Visual Studio Code - 1 running window"),
            "Visual Studio Code"
        );
        assert_eq!(normalize_button_name("(5) Telegram - 1 окно"), "Telegram");
        assert_eq!(
            normalize_button_name("[2] Discord - Закреплено"),
            "Discord"
        );
        assert_eq!(
            normalize_button_name("YouTube — Mozilla Firefox - 3 окна в работе"),
            "YouTube — Mozilla Firefox"
        );
    }

    #[test]
    fn matches_multiprocess_chrome_and_edge_sessions() {
        let sessions = vec![
            session(
                0,
                1001,
                r"C:\Program Files\Google\Chrome\Application\chrome.exe",
                "",
                &["YouTube - Google Chrome"],
            ),
            session(
                1,
                1002,
                r"C:\Program Files\Google\Chrome\Application\chrome.exe",
                "",
                &["YouTube - Google Chrome"],
            ),
            session(
                2,
                2001,
                r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
                "",
                &["Microsoft Edge"],
            ),
        ];

        let q = TaskbarButtonQuery {
            automation_id: "Appid: Chrome".to_string(),
            name: "Google Chrome - 2 окна в работе".to_string(),
        };
        assert_eq!(match_sessions(&q, &sessions), vec![0, 1]);

        let q_edge = TaskbarButtonQuery {
            automation_id: "Appid: MSEdge".to_string(),
            name: "Microsoft Edge".to_string(),
        };
        assert_eq!(match_sessions(&q_edge, &sessions), vec![2]);
    }

    #[test]
    fn matches_firefox_with_hex_appid_via_window_title() {
        let sessions = vec![
            session(
                0,
                3001,
                r"C:\Program Files\Mozilla Firefox\firefox.exe",
                "",
                &["Twitch — Mozilla Firefox"],
            ),
            session(
                1,
                3002,
                r"C:\Program Files\Mozilla Firefox\firefox.exe",
                "",
                &["Twitch — Mozilla Firefox"],
            ),
        ];

        let q = TaskbarButtonQuery {
            automation_id: "Appid: 308046B0AF4A39CB".to_string(),
            name: "Twitch — Mozilla Firefox - 1 окно в работе".to_string(),
        };
        assert_eq!(match_sessions(&q, &sessions), vec![0, 1]);
    }

    #[test]
    fn matches_uwp_spotify_discord_telegram_and_games() {
        let sessions = vec![
            session(
                0,
                4001,
                r"C:\Program Files\WindowsApps\SpotifyAB.SpotifyMusic_1.2.3.4_x64__zpdnekdrzrea0\Spotify.exe",
                "Spotify",
                &["Spotify Premium"],
            ),
            session(
                1,
                4002,
                r"C:\Users\User\AppData\Local\Discord\app-1.0.9000\Discord.exe",
                "",
                &["#general - Discord"],
            ),
            session(
                2,
                4003,
                r"C:\Users\User\AppData\Roaming\Telegram Desktop\Telegram.exe",
                "",
                &["Telegram"],
            ),
            session(
                3,
                4004,
                r"D:\Games\Cyberpunk 2077\bin\x64\Cyberpunk2077.exe",
                "Cyberpunk 2077",
                &["Cyberpunk 2077 (C) 2020 by CD Projekt RED"],
            ),
        ];

        assert_eq!(
            match_sessions(
                &TaskbarButtonQuery {
                    automation_id: "Appid: SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify".to_string(),
                    name: "Spotify".to_string(),
                },
                &sessions,
            ),
            vec![0]
        );
        assert_eq!(
            match_sessions(
                &TaskbarButtonQuery {
                    automation_id: "Appid: com.squirrel.Discord.Discord".to_string(),
                    name: "Discord".to_string(),
                },
                &sessions,
            ),
            vec![1]
        );
        assert_eq!(
            match_sessions(
                &TaskbarButtonQuery {
                    automation_id: r"Appid: C:\Users\User\AppData\Roaming\Telegram Desktop\Telegram.exe".to_string(),
                    name: "(4) Telegram".to_string(),
                },
                &sessions,
            ),
            vec![2]
        );
        assert_eq!(
            match_sessions(
                &TaskbarButtonQuery {
                    automation_id: r"Appid: D:\Games\Cyberpunk 2077\bin\x64\Cyberpunk2077.exe".to_string(),
                    name: "Cyberpunk 2077".to_string(),
                },
                &sessions,
            ),
            vec![3]
        );
    }

    #[test]
    fn returns_empty_when_app_has_no_audio_session() {
        let sessions = vec![session(
            0,
            1001,
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            "",
            &["Google Chrome"],
        )];

        let q = TaskbarButtonQuery {
            automation_id: "Appid: Microsoft.WindowsNotepad_8wekyb3d8bbwe!App".to_string(),
            name: "Блокнот".to_string(),
        };
        assert!(match_sessions(&q, &sessions).is_empty());
    }

    #[test]
    fn normalizes_russian_open_window_suffixes() {
        assert_eq!(normalize_button_name("Telegram - 1 открытое окно"), "Telegram");
        assert_eq!(
            normalize_button_name("Google Chrome - 2 открытых окна"),
            "Google Chrome"
        );
        assert_eq!(normalize_button_name("Discord - 5 открытых окон"), "Discord");
    }

    #[test]
    fn handles_non_ascii_and_emoji_in_automation_id_without_panic() {
        let sessions = vec![session(
            0,
            1001,
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            "",
            &["Google Chrome"],
        )];

        for id in ["Запуск", "🎵Музыка", "Пр🎵", "Appid: Привет🎵"] {
            let q = TaskbarButtonQuery {
                automation_id: id.to_string(),
                name: "Неизвестное приложение".to_string(),
            };
            assert!(match_sessions(&q, &sessions).is_empty());
        }
    }

    #[test]
    fn does_not_match_browser_tab_when_button_appid_is_another_app() {
        let sessions = vec![session(
            0,
            1001,
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            "",
            &["Steam Store - Google Chrome", "Блокнот онлайн - Google Chrome"],
        )];

        let steam_btn = TaskbarButtonQuery {
            automation_id: "Appid: Valve.Steam".to_string(),
            name: "Steam".to_string(),
        };
        assert!(match_sessions(&steam_btn, &sessions).is_empty());

        let notepad_btn = TaskbarButtonQuery {
            automation_id: "Appid: Microsoft.WindowsNotepad_8wekyb3d8bbwe!App".to_string(),
            name: "Блокнот".to_string(),
        };
        assert!(match_sessions(&notepad_btn, &sessions).is_empty());
    }
}
