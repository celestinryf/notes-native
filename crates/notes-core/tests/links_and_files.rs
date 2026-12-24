use notes_core::books::{Book, Page, heading_title, split_at_headings};
use notes_core::files::{
    FileKind, FileRef, IMAGE_EXT, ext_of, file_stamp, has_own_view, image_base_for, image_mime, is_html_page_file, is_linked_file, is_ooxml_word_file, is_page_file,
    is_recycle_bin_path, is_table_file, is_tex_file, is_web_link_file, is_windows_bin_path, iso_time, size_text,
};
use notes_core::github::{
    GithubStatus, account_sentence, git_error_text, github_button_label, is_auth_failure, is_github_https, is_linked_notice, repo_name_problem, valid_repo_name,
};
use notes_core::js::{decode_uri_component, encode_uri_component};
use notes_core::links::{
    VaultLinks, link_leaf, local_page_address, loopback_url, note_link_ids, stem_of, vault_links, web_address_from, web_link_file_text, web_link_name, web_link_target,
    wiki_link_label, wiki_link_name, wiki_link_target,
};
use notes_core::text::{mailto_for, truncate};

#[path = "support/strings.rs"]
mod strings;

use strings::strings;

fn text_file(path: &str) -> FileRef<'_> {
    FileRef::new(path, FileKind::Text)
}

#[test]
fn html_files_and_url_shortcuts_are_pages_with_their_own_view_markdown_csv_and_other_files_are_not() {
    assert!(is_html_page_file(text_file("board.html")));
    assert!(is_html_page_file(text_file("OLD.HTM")));
    assert!(is_web_link_file(text_file("dev.url")));
    assert!(is_page_file(text_file("board.html")));
    assert!(is_page_file(text_file("dev.url")));
    assert!(!is_page_file(text_file("notes.md")));
    assert!(!is_page_file(text_file("data.csv")));
    assert!(!is_page_file(FileRef::new("C:\\x\\page.html", FileKind::Binary)), "a binary file is not a page");
    assert!(!is_page_file(FileRef::default()));
    assert!(has_own_view(text_file("data.csv")));
    assert!(has_own_view(text_file("board.html")));
    assert!(has_own_view(text_file("dev.url")));
    assert!(!has_own_view(text_file("tool.py")));
    assert!(is_table_file(text_file("x.TSV")));
    assert!(is_tex_file(text_file("paper.LTX")));
    assert!(!is_tex_file(FileRef::new("paper.tex", FileKind::Pdf)));
}

#[test]
fn web_link_target_reads_url_from_the_internet_shortcut_section_only() {
    assert_eq!(web_link_target("[InternetShortcut]\r\nURL=http://localhost:5173/\r\n").as_deref(), Some("http://localhost:5173/"));
    assert_eq!(web_link_target("[InternetShortcut]\nIconIndex=0\n  url = http://127.0.0.1:8000/app  \n").as_deref(), Some("http://127.0.0.1:8000/app"));
    assert_eq!(web_link_target("[DEFAULT]\nBASEURL=http://other/\n[InternetShortcut]\nURL=http://localhost:3000/").as_deref(), Some("http://localhost:3000/"));
    assert_eq!(web_link_target("[DEFAULT]\nURL=http://wrong/\n"), None, "a URL outside the section is ignored");
    assert_eq!(web_link_target("URL=http://localhost/"), None, "no section, no address");
    assert_eq!(web_link_target("[InternetShortcut]\nURL=\n"), None, "an empty address is no address");
    assert_eq!(web_link_target(""), None);
    assert_eq!(web_link_target(&web_link_file_text("http://localhost:5173/")).as_deref(), Some("http://localhost:5173/"), "what Notes writes it reads back");
}

#[test]
fn loopback_url_accepts_only_http_pages_on_this_computer() {
    for (raw, href) in [
        ("http://localhost:5173", "http://localhost:5173/"),
        ("https://LOCALHOST:8443/app?x=1#top", "https://localhost:8443/app?x=1#top"),
        ("http://127.0.0.1:8000/", "http://127.0.0.1:8000/"),
        ("http://127.1.2.3/", "http://127.1.2.3/"),
        ("http://[::1]:3000/", "http://[::1]:3000/"),
        ("http://app.localhost:5173/", "http://app.localhost:5173/"),
        ("  http://localhost:1234  ", "http://localhost:1234/"),
    ] {
        assert_eq!(loopback_url(raw).as_deref(), Some(href), "{raw}");
    }
    for raw in [
        "https://example.com/",
        "http://localhost.example.com/",
        "http://192.168.1.10:8080/",
        "http://128.0.0.1/",
        "ftp://localhost/",
        "file:///C:/x.html",
        "javascript:alert(1)",
        "http://user:pass@localhost/",
        "http://user@localhost/",
        "not a url",
        "",
    ] {
        assert_eq!(loopback_url(raw), None, "{raw}");
    }
}

#[test]
fn local_page_address_turns_what_people_type_into_a_local_address() {
    assert_eq!(local_page_address("5173").as_deref(), Some("http://localhost:5173/"));
    assert_eq!(local_page_address("localhost:5173").as_deref(), Some("http://localhost:5173/"));
    assert_eq!(local_page_address("127.0.0.1:8000/docs").as_deref(), Some("http://127.0.0.1:8000/docs"));
    assert_eq!(local_page_address("https://localhost:8443").as_deref(), Some("https://localhost:8443/"));
    assert_eq!(local_page_address("example.com"), None);
    assert_eq!(local_page_address("https://example.com"), None);
    assert_eq!(local_page_address("   "), None);
    assert_eq!(web_address_from(""), "");
    assert_eq!(web_address_from("ftp://x"), "ftp://x", "a typed scheme is kept, and then refused");
}

#[test]
fn web_link_name_names_the_shortcut_after_the_host_and_port() {
    assert_eq!(web_link_name("http://localhost:5173/"), "localhost 5173");
    assert_eq!(web_link_name("http://127.0.0.1/"), "127.0.0.1");
    assert_eq!(web_link_name("http://[::1]:3000/"), "localhost 3000");
    assert_eq!(web_link_name("http://localhost:80/"), "localhost", "the default port is no port");
    assert_eq!(web_link_name("not a url"), "Web page");
}

#[test]
fn mailto_for_encodes_the_note_and_caps_long_ones_with_a_notice() {
    let m = mailto_for("Plan & go", "line 1\n**bold**", 0);
    assert!(!m.truncated);
    assert!(m.url.starts_with("mailto:?subject=Plan%20%26%20go&body=line%201%0A**bold**"), "{}", m.url);
    let long = mailto_for("Long", &"x".repeat(5000), 0);
    assert!(long.truncated);
    assert!(long.url.len() <= 1900, "kept under what mail clients accept: {}", long.url.len());
    assert!(decode_uri_component(&long.url).unwrap_or_default().to_lowercase().contains("truncated"));
    let cjk = mailto_for("CJK", &"日本語の文章\n".repeat(400), 0);
    assert!(cjk.url.len() <= 1900, "encoded length capped: {}", cjk.url.len());
    assert!(decode_uri_component(&cjk.url).is_some_and(|d| d.starts_with("mailto:?subject=CJK&body=日本語の文章\n日本語の文章")));
    assert_eq!(truncate(&format!("{}😀{}", "a".repeat(58), "b".repeat(20)), 60), format!("{}😀…", "a".repeat(58)));
    let long_title = mailto_for(&"長い題名".repeat(300), &"x".repeat(3000), 0);
    assert!(long_title.url.len() <= 1900, "long title still capped: {}", long_title.url.len());
    assert!(decode_uri_component(&long_title.url).unwrap_or_default().contains("Truncated"), "body cut with notice");
    for n in 1700..1760 {
        let m = mailto_for("E", &format!("{}{}", "a".repeat(n), "😀".repeat(300)), 0);
        let decoded = decode_uri_component(&m.url).unwrap_or_else(|| panic!("decodes at n={n}"));
        assert!(!decoded.contains('\u{FFFD}'), "no broken character at n={n}");
        assert!(m.url.len() <= 1900, "capped at n={n}");
    }
}

#[test]
fn encode_uri_component_matches_javascript_and_decodes_back() {
    assert_eq!(encode_uri_component("a b&c/é😀-_.!~*'()"), "a%20b%26c%2F%C3%A9%F0%9F%98%80-_.!~*'()");
    for s in ["", "plain", "a%b", "日本語", "😀 x"] {
        assert_eq!(decode_uri_component(&encode_uri_component(s)).as_deref(), Some(s));
    }
    for bad in ["%", "%E0", "%zz", "%C3%28"] {
        assert_eq!(decode_uri_component(bad), None, "{bad}");
    }
}

#[test]
fn note_links_read_ids_once_in_order_and_lower_case() {
    assert_eq!(note_link_ids("see note://ABCDEF12-3 and note://abcdef12-3, note://0123456789"), strings(&["abcdef12-3", "0123456789"]));
    assert!(note_link_ids("note://abc and note://xyz12345").is_empty(), "too short, or not hex");
}

#[test]
fn wiki_links_name_their_target_and_label_their_alias_heading_and_block() {
    assert_eq!(wiki_link_target(" Plan#Goals|the plan "), "Plan");
    assert_eq!(wiki_link_target("a^block"), "a");
    assert_eq!(wiki_link_name("./Folder\\Plan.md"), "folder/plan.md");
    assert_eq!(wiki_link_name("//Root"), "root");
    assert_eq!(wiki_link_label("Plan|the plan"), "the plan");
    assert_eq!(wiki_link_label("Plan\\|the plan"), "the plan", "an escaped bar inside a table still splits");
    assert_eq!(wiki_link_label("Plan.md#Goals^b1"), "Plan > Goals");
    assert_eq!(wiki_link_label("#Goals"), "Goals");
    assert_eq!(wiki_link_label("Plan.MDX"), "Plan");
    assert_eq!(wiki_link_label("  "), "[[  ]]");
}

#[test]
fn vault_links_collect_wiki_names_and_relative_paths_outside_code() {
    let body =
        "[[Plan]] and [[plan|again]] [x](Notes/My%20note.md#h) [y](<a b.md>) [w](https://x.y) [m](mailto:a@b)\n`[[code]]`\n```\n[[fenced]]\n```\n[bad](%E0.md) [win](a\\b.md?q)";
    assert_eq!(vault_links(body), VaultLinks { names: strings(&["plan"]), paths: strings(&["Notes/My note.md", "a b.md", "%E0.md", "a/b.md"]) });
    assert_eq!(vault_links(""), VaultLinks::default());
}

#[test]
fn link_leaf_and_stem_of_take_the_last_name_and_drop_one_extension() {
    assert_eq!(link_leaf("A/B/Plan.MD"), "plan.md");
    assert_eq!(link_leaf("Plan"), "plan");
    assert_eq!(stem_of("plan.final.md"), "plan.final");
    assert_eq!(stem_of(".hidden"), ".hidden");
    assert_eq!(stem_of("plain"), "plain");
}

#[test]
fn files_have_an_extension_a_mime_type_and_a_folder_address() {
    assert_eq!(ext_of("C:\\a\\B.TXT"), "txt");
    assert_eq!(ext_of("C:\\a\\README"), "readme", "no dot gives the whole name, as notes-app does");
    assert_eq!(image_mime("jpg"), Some("image/jpeg"));
    assert_eq!(image_mime("svg"), None);
    assert_eq!(image_base_for("C:\\Users\\x y\\Notes\\a.md").as_deref(), Some("file:///C:/Users/x%20y/Notes/"));
    assert_eq!(image_base_for("/home/x/a.md").as_deref(), Some("file:///home/x/"));
    assert_eq!(image_base_for("\\\\server\\share\\a.md"), None, "a network path has no file address here");
    assert_eq!(image_base_for(""), None);
    assert!(is_ooxml_word_file(FileRef::new("a.DOCM", FileKind::Docx)));
    assert!(!is_ooxml_word_file(FileRef::new("a.doc", FileKind::Docx)));
}

#[test]
fn size_text_rounds_half_up_like_javascript() {
    assert_eq!(size_text(0), "0 B");
    assert_eq!(size_text(1023), "1023 B");
    assert_eq!(size_text(1024), "1 KB");
    assert_eq!(size_text(1536), "2 KB");
    assert_eq!(size_text(1535), "1 KB");
    assert_eq!(size_text(1024 * 1024), "1.0 MB");
    assert_eq!(size_text(1_310_720), "1.3 MB", "exactly 1.25 MB rounds up, as toFixed does");
    assert_eq!(size_text(u64::MAX), "17592186044416.0 MB");
}

#[test]
fn file_stamps_and_iso_times_match_javascript_dates() {
    assert_eq!(iso_time(0).as_deref(), Some("1970-01-01T00:00:00.000Z"));
    assert_eq!(iso_time(1_765_703_102_123).as_deref(), Some("2025-12-14T09:05:02.123Z"));
    assert_eq!(iso_time(-1).as_deref(), Some("1969-12-31T23:59:59.999Z"));
    assert_eq!(iso_time(951_782_400_000).as_deref(), Some("2000-02-29T00:00:00.000Z"));
    assert_eq!(iso_time(253_402_300_800_000).as_deref(), Some("+010000-01-01T00:00:00.000Z"));
    assert_eq!(iso_time(-62_198_755_200_000).as_deref(), Some("-000001-01-01T00:00:00.000Z"));
    assert_eq!(iso_time(8_640_000_000_000_001), None);
    assert_eq!(iso_time(i64::MIN), None, "the most negative time is refused, not overflowed");
    assert_eq!(iso_time(i64::MAX), None);
    assert_eq!(file_stamp(1_765_703_102_123).as_deref(), Some("2025-12-14T09-05-02-123Z"));
}

#[test]
fn recycle_bin_and_trash_paths_are_recognised_and_nothing_else() {
    assert!(is_windows_bin_path("C:\\$Recycle.Bin\\S-1-5\\$R1.md"));
    assert!(is_windows_bin_path("d:/$RECYCLE.BIN/x"));
    assert!(is_recycle_bin_path("/Users/k/.Trash/a.md"));
    assert!(is_recycle_bin_path("/Volumes/USB/.Trashes/501/a.md"));
    assert!(!is_recycle_bin_path("/Users/k/.Trash/sub/a.md"));
    assert!(!is_recycle_bin_path("C:\\Notes\\$Recycle.Bin.md"));
    assert!(!is_recycle_bin_path(""));
    assert!(is_linked_file(None, Some("C:\\a.md")));
    assert!(!is_linked_file(Some("v"), Some("C:\\a.md")));
    assert!(!is_linked_file(None, None));
}

#[test]
fn github_repository_names_follow_githubs_rules() {
    for ok in ["notes", "my.notes-2_x", &"a".repeat(100)] {
        assert!(valid_repo_name(ok), "{ok}");
    }
    for bad in ["", ".", "..", "x.git", "X.GIT", "has space", "ünï", &"a".repeat(101)] {
        assert!(!valid_repo_name(bad), "{bad}");
    }
    assert_eq!(repo_name_problem(""), "Give the repository a name.");
    assert_eq!(repo_name_problem("ok"), "");
    assert!(repo_name_problem("a b").starts_with("A repository name uses"));
    assert!(is_github_https(" https://GitHub.com/me/notes "));
    assert!(!is_github_https("git@github.com:me/notes"));
}

#[test]
fn github_labels_and_sentences_follow_the_sign_in_state() {
    let signed_in = GithubStatus { signed_in: true, login: Some("kit".to_owned()), ..GithubStatus::default() };
    let rejected = GithubStatus { rejected_login: Some("old".to_owned()), ..GithubStatus::default() };
    assert_eq!(github_button_label(None, ""), "Sync with GitHub…");
    assert_eq!(github_button_label(None, "https://github.com/x/y"), "Sign in with GitHub…");
    assert_eq!(github_button_label(Some(&signed_in), ""), "Choose a repository…");
    assert_eq!(github_button_label(Some(&signed_in), "r"), "Change repository…");
    assert_eq!(account_sentence(Some(&signed_in)), "Signed in to GitHub as kit.");
    assert_eq!(account_sentence(Some(&rejected)), "Sign in again as old to keep syncing.");
    assert!(account_sentence(None).starts_with("Not signed in to GitHub."));
}

#[test]
fn git_errors_read_as_plain_sentences_and_keep_the_details() {
    let cases = [
        ("remote: error: GH001: Large files detected", "A file is over GitHub's 100 MB limit"),
        ("fatal: Authentication failed for 'https://github.com/x'", "GitHub did not accept the sign-in"),
        ("remote: Permission to x/y.git denied to kit.", "GitHub did not let this account write"),
        ("fatal: unable to access 'https://github.com/': Could not resolve host", "Notes could not reach GitHub"),
        (" ! [rejected]        main -> main (fetch first)", "GitHub has versions from another computer"),
        ("fatal: too old to merge", "Syncing needs git 2.41 or newer"),
        ("Files outside the notes folder were not saved to history: a.md", "Some files outside the notes folder"),
        ("push failed: something new", "The sync failed."),
        ("something new", "History could not save a version."),
    ];
    for (raw, start) in cases {
        let e = git_error_text(raw).unwrap_or_else(|| panic!("{raw}"));
        assert!(e.text.starts_with(start), "{raw} -> {}", e.text);
        assert_eq!(e.details, raw);
    }
    assert_eq!(git_error_text(""), None);
    assert!(is_auth_failure("Permission denied (publickey)."));
    assert!(!is_auth_failure("returned error: 403"));
    assert!(is_linked_notice("Files outside the notes folder were not saved to history"));
    assert!(!is_linked_notice("x Files outside the notes folder were not saved to history"));
}

#[test]
fn heading_titles_drop_markdown_and_keep_escaped_characters() {
    assert_eq!(heading_title("**Bold** and _it_ and `code`"), "Bold and it and code");
    assert_eq!(heading_title("[link](x) ![pic](y.png) <b>tag</b>"), "link pic tag");
    assert_eq!(heading_title("snake_case_name stays"), "snake_case_name stays");
    assert_eq!(heading_title("__dunder__ and ~~gone~~"), "dunder and gone");
    assert_eq!(heading_title("\\*not bold\\* &amp; &lt;b&gt; &quot;q&quot; &#39;s"), "*not bold* & <b> \"q\" 's");
    assert_eq!(heading_title("  spaced \t out  "), "spaced out");
}

fn page(title: &str, body: &str) -> Page {
    Page { title: title.to_owned(), body: body.to_owned() }
}

#[test]
fn a_book_splits_at_its_top_headings_and_takes_its_name_from_a_lone_title() {
    let md = "# Field Guide\n\nAn intro.\n\n## Birds\nRobins.\n\n### Small\nWrens.\n\n## Trees\n\nOaks.\n";
    assert_eq!(
        split_at_headings(md, "File"),
        Book { name: "Field Guide".to_owned(), level: 2, pages: vec![page("Introduction", "An intro."), page("Birds", "Robins.\n\n### Small\nWrens."), page("Trees", "Oaks.")] }
    );
}

#[test]
fn a_book_without_a_lone_title_uses_the_file_name_and_cuts_at_every_top_heading() {
    let md = "# One\r\nA\r\n# Two\r\nB";
    assert_eq!(split_at_headings(md, " notes "), Book { name: "notes".to_owned(), level: 1, pages: vec![page("One", "A"), page("Two", "B")] });
}

#[test]
fn headings_inside_code_fences_never_cut_a_book() {
    let md = "## A\n```\n# not a heading\n~~~\n## still code\n```\ntext\n~~~~\n## also code\n~~~~\n## B\nend";
    let book = split_at_headings(md, "F");
    assert_eq!(book.pages.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), vec!["A", "B"]);
}

#[test]
fn a_book_with_no_headings_has_no_pages_and_a_name() {
    assert_eq!(split_at_headings("just text", ""), Book { name: "Book".to_owned(), level: 0, pages: vec![] });
    assert_eq!(split_at_headings("# Only title\ntext", "F"), Book { name: "Only title".to_owned(), level: 0, pages: vec![] });
    assert_eq!(split_at_headings("## \n## #\nx", "F").pages, vec![page("Untitled", ""), page("Untitled", "x")]);
}

#[test]
fn every_picture_extension_has_its_type_and_nothing_else_reads_as_a_picture() {
    assert_eq!(IMAGE_EXT, ["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "avif"], "notes-app's IMAGE_EXT, in its order");
    assert!(IMAGE_EXT.iter().all(|ext| image_mime(ext).is_some_and(|mime| mime.starts_with("image/"))));
    for other in ["svg", "tiff", "heic", "md", "", "PNG"] {
        assert_eq!(image_mime(other), None, "{other}");
    }
    for rel in ["a.png", "Trip/IMG_0001.JPG", "x.jpeg", "x.gif", "x.webp", "x.bmp", "x.ico", "x.avif"] {
        assert!(notes_core::history::is_picture_path(rel), "{rel}");
    }
    for rel in ["Note.md", "png", "Trip/png.md", "x.mdlock", "x.png.md", "Trip.png/notes"] {
        assert!(!notes_core::history::is_picture_path(rel), "{rel}");
    }
}
