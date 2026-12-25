use std::fs;
use std::path::{Path, PathBuf};

#[cfg(windows)]
use notes_core::claude_bin::resolve_pnpm;
use notes_core::claude_bin::{API_BILLING_VARS, Launch, Spec, check_subscription_auth, launch_spec, resolve_claude, resolve_node, shim_target, subscription_env};

fn tmp() -> tempfile::TempDir {
    tempfile::Builder::new().prefix("notes-cb-").tempdir().expect("a scratch folder")
}

fn write(path: &Path, text: &str) {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).expect("the folder is made");
    }
    fs::write(path, text).expect("the file is written");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("the file is made runnable");
    }
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

fn dirs(list: &[&Path]) -> Vec<PathBuf> {
    list.iter().map(|p| p.to_path_buf()).collect()
}

#[cfg(windows)]
#[test]
fn an_npm_cmd_shim_is_resolved_to_the_executable_it_runs_never_run_through_a_shell() {
    let bin = tmp();
    let exe = bin.path().join("node_modules").join("@anthropic-ai").join("claude-code").join("bin").join("claude.exe");
    write(&exe, "MZ");
    write(
        &bin.path().join("claude.cmd"),
        "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\nSETLOCAL\r\nCALL :find_dp0\r\n\"%dp0%\\node_modules\\@anthropic-ai\\claude-code\\bin\\claude.exe\"   %*\r\n",
    );
    write(&bin.path().join("claude"), "#!/bin/sh\nexec node \"$basedir/node_modules/@anthropic-ai/claude-code/cli.js\" \"$@\"\n");
    let (empty, home) = (tmp(), tmp());
    let spec = resolve_claude(None, &dirs(&[empty.path(), bin.path()]), Some(home.path())).expect("claude is found");
    assert_eq!(spec, Spec { file: exe.clone(), is_script: false });
    let launch = launch_spec(&spec, &args(&["-p", "hello\n& calc %PATH%"]), None).expect("an executable launches as it is");
    assert_eq!(launch.file, exe);
    assert_eq!(launch.args, args(&["-p", "hello\n& calc %PATH%"]), "prompt passed as one argv entry, untouched");
}

#[test]
fn a_shim_pointing_at_a_cli_js_runs_under_node_a_js_override_does_too_a_missing_target_gives_none() {
    let bin = tmp();
    let cli = bin.path().join("node_modules").join("@anthropic-ai").join("claude-code").join("cli.js");
    write(&cli, "// cli");
    if cfg!(windows) {
        write(&bin.path().join("claude.cmd"), "@ECHO off\r\nnode  \"%~dp0\\node_modules\\@anthropic-ai\\claude-code\\cli.js\" %*\r\n");
    } else {
        write(&bin.path().join("claude"), "#!/bin/sh\nexec node \"$basedir/node_modules/@anthropic-ai/claude-code/cli.js\" \"$@\"\n");
    }
    let home = tmp();
    let spec = resolve_claude(None, &dirs(&[bin.path()]), Some(home.path())).expect("claude is found");
    assert_eq!(spec, Spec { file: cli.clone(), is_script: true });
    let fake_node = bin.path().join(if cfg!(windows) { "node.exe" } else { "node" });
    write(&fake_node, "node");
    let node = resolve_node(&dirs(&[bin.path()]));
    assert_eq!(node.as_deref(), Some(fake_node.as_path()));
    let launch = launch_spec(&spec, &args(&["-p", "x"]), node.as_deref());
    assert_eq!(launch, Some(Launch { file: fake_node.clone(), args: vec![cli.to_string_lossy().into_owned(), "-p".to_owned(), "x".to_owned()] }));
    assert_eq!(launch_spec(&spec, &args(&["-p", "x"]), None), None, "with no node a script cannot launch: the app has no Node.js of its own to host it");
    assert_eq!(resolve_claude(Some(&cli), &[], None), Some(Spec { file: cli.clone(), is_script: true }));
    let (empty, home) = (tmp(), tmp());
    assert_eq!(resolve_claude(None, &dirs(&[empty.path()]), Some(home.path())), None);
    let broken = tmp();
    if cfg!(windows) {
        write(&broken.path().join("claude.cmd"), "\"%dp0%\\nowhere\\claude.exe\" %*\r\n");
    } else {
        write(&broken.path().join("claude"), "#!/bin/sh\nexec node \"$basedir/nowhere/cli.js\"\n");
    }
    let home = tmp();
    assert_eq!(resolve_claude(None, &dirs(&[broken.path()]), Some(home.path())), None);
}

#[cfg(unix)]
#[test]
fn a_program_that_is_not_a_shell_shim_is_run_as_it_is_even_when_it_mentions_basedir() {
    let bin = tmp();
    let program = bin.path().join("claude");
    write(&bin.path().join("cli.js"), "// cli");
    write(&program, "#!/usr/bin/env node\nconst shim = \"$basedir/cli.js\";\n");
    let home = tmp();
    let found = || resolve_claude(None, &dirs(&[bin.path()]), Some(home.path()));
    assert_eq!(found(), Some(Spec { file: program.clone(), is_script: false }));
    write(&program, "\x7fELF\x02\x01\x01\0$basedir/cli.js");
    assert_eq!(found(), Some(Spec { file: program.clone(), is_script: false }));
    write(&bin.path().join("pkg").join("claude"), "#!/usr/bin/env node\n");
    write(&program, "#!/bin/sh\nbasedir=$(dirname \"$0\")\nexec \"$basedir/pkg/claude\" \"$@\"\n");
    assert_eq!(found(), Some(Spec { file: program, is_script: false }), "a shim to a program with no extension runs as it is");
}

#[cfg(windows)]
#[test]
fn an_nvm_style_shim_that_mentions_a_sibling_node_exe_still_resolves_to_the_script_json_never_matches_js() {
    let bin = tmp();
    let cli = bin.path().join("node_modules").join("@anthropic-ai").join("claude-code").join("cli.js");
    write(&cli, "// cli");
    write(&bin.path().join("node.exe"), "MZ");
    write(&bin.path().join("package.json"), "{}");
    write(
        &bin.path().join("claude.cmd"),
        "@ECHO off\r\nSETLOCAL\r\nSET \"_prog=node\"\r\nIF EXIST \"%dp0%\\node.exe\" (SET \"_prog=%dp0%\\node.exe\")\r\nREM \"%dp0%\\package.json\"\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\@anthropic-ai\\claude-code\\cli.js\" %*\r\n",
    );
    let home = tmp();
    assert_eq!(resolve_claude(None, &dirs(&[bin.path()]), Some(home.path())), Some(Spec { file: cli.clone(), is_script: true }));
    assert_eq!(shim_target(&bin.path().join("claude.cmd")), Some(cli));
}

#[cfg(windows)]
#[test]
fn the_native_installer_location_is_found_when_path_has_nothing() {
    let home = tmp();
    let exe = home.path().join(".local").join("bin").join("claude.exe");
    write(&exe, "MZ");
    assert_eq!(resolve_claude(None, &[], Some(home.path())), Some(Spec { file: exe, is_script: false }));
}

#[cfg(windows)]
#[test]
fn pnpm_is_found_through_its_cmd_shim_and_in_localappdata_pnpm_bin_when_path_has_not_caught_up() {
    let local_app_data = tmp();
    let bin = local_app_data.path().join("pnpm").join("bin");
    let exe = local_app_data.path().join("pnpm").join("global").join("v11").join("abc123").join("node_modules").join("pnpm").join("pnpm.exe");
    write(&exe, "MZ");
    fs::create_dir_all(&bin).expect("the bin folder is made");
    write(
        &bin.join("pnpm.cmd"),
        "@SETLOCAL\r\n@GOTO #_undefined_# 2>NUL || (IF \"%_PNPM_RESTORE_TITLE%\"==\"1\" TITLE %COMSPEC%) & \"%~dp0\\..\\global\\v11\\abc123\\node_modules\\pnpm\\pnpm.exe\"  %*\r\n",
    );
    let node = Path::new("node.exe");
    assert_eq!(resolve_pnpm(node, &dirs(&[&bin]), &[]), Some(Launch { file: exe.clone(), args: Vec::new() }), "on PATH");
    let other = tmp();
    let env = vec![("LOCALAPPDATA".to_owned(), local_app_data.path().to_string_lossy().into_owned())];
    assert_eq!(resolve_pnpm(node, &dirs(&[other.path()]), &env), Some(Launch { file: exe, args: Vec::new() }), "PATH predates the install");
    assert_eq!(resolve_pnpm(node, &dirs(&[other.path()]), &[]), None);
}

#[cfg(windows)]
#[test]
fn pnpm_is_found_in_pnpm_home_itself_and_a_pnpm_that_is_a_script_runs_under_the_given_node() {
    let home = tmp();
    let exe = home.path().join("pnpm.exe");
    write(&exe, "MZ");
    let env = vec![("PNPM_HOME".to_owned(), home.path().to_string_lossy().into_owned())];
    assert_eq!(resolve_pnpm(Path::new("node.exe"), &[], &env), Some(Launch { file: exe, args: Vec::new() }));
    let npm_global = tmp();
    let cjs = npm_global.path().join("node_modules").join("pnpm").join("bin").join("pnpm.cjs");
    write(&cjs, "// pnpm");
    write(&npm_global.path().join("pnpm.cmd"), "@ECHO off\r\nnode  \"%~dp0\\node_modules\\pnpm\\bin\\pnpm.cjs\" %*\r\n");
    let node = Path::new("C:\\node\\node.exe");
    assert_eq!(resolve_pnpm(node, &dirs(&[npm_global.path()]), &[]), Some(Launch { file: node.to_path_buf(), args: vec![cjs.to_string_lossy().into_owned()] }));
}

#[test]
fn subscription_env_drops_every_variable_that_would_bill_api_credits_and_keeps_the_rest() {
    let env: Vec<(String, String)> = [
        ("PATH", "x"),
        ("ANTHROPIC_API_KEY", "sk"),
        ("anthropic_auth_token", "t"),
        ("CLAUDE_CODE_USE_BEDROCK", "1"),
        ("CLAUDE_CODE_USE_VERTEX", "1"),
        ("CLAUDE_CODE_USE_FOUNDRY", "1"),
        ("CLAUDE_CODE_OAUTH_TOKEN", "sub"),
        ("ANTHROPIC_MODEL", "m"),
    ]
    .iter()
    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
    .collect();
    let out = subscription_env(env.clone());
    let kept: Vec<(&str, &str)> = out.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    assert_eq!(kept, vec![("PATH", "x"), ("CLAUDE_CODE_OAUTH_TOKEN", "sub"), ("ANTHROPIC_MODEL", "m")]);
    assert_eq!(env[1], ("ANTHROPIC_API_KEY".to_owned(), "sk".to_owned()), "the input is not modified");
    assert_eq!(API_BILLING_VARS.len(), 5);
}

#[test]
fn check_subscription_auth_accepts_only_a_claude_ai_login_on_the_first_party_api() {
    let ok = |v: serde_json::Value| check_subscription_auth(&v.to_string());
    use serde_json::json;
    assert_eq!(ok(json!({ "loggedIn": true, "authMethod": "claude.ai", "apiProvider": "firstParty", "subscriptionType": "max" })), Ok(Some("max".to_owned())));
    assert_eq!(ok(json!({ "loggedIn": true, "authMethod": "claude.ai" })), Ok(None), "older versions omit the provider and plan");
    assert!(ok(json!({ "loggedIn": false })).unwrap_err().contains("not signed in"));
    assert!(ok(json!({ "loggedIn": true, "authMethod": "apiKey" })).unwrap_err().contains("apiKey, which bills API credits"));
    assert!(ok(json!({ "loggedIn": true })).unwrap_err().contains("an API key"));
    assert!(ok(json!({ "loggedIn": true, "authMethod": "claude.ai", "apiProvider": "bedrock" })).unwrap_err().contains("bedrock"));
    for bad in ["", "Usage: claude [options]", "null", "42"] {
        assert!(check_subscription_auth(bad).is_err(), "{bad}");
    }
    assert!(check_subscription_auth("\n  {\"loggedIn\":true,\"authMethod\":\"claude.ai\"}\n").is_ok(), "whitespace around the JSON is fine");
}

#[test]
fn a_cmd_shim_is_read_the_same_way_on_every_system_skipping_node_and_json_and_resolving_parent_folders() {
    let bin = tmp();
    let cli = bin.path().join("node_modules").join("@anthropic-ai").join("claude-code").join("cli.js");
    write(&cli, "// cli");
    write(&bin.path().join("node.exe"), "MZ");
    write(&bin.path().join("package.json"), "{}");
    let nvm = bin.path().join("claude.cmd");
    write(
        &nvm,
        "IF EXIST \"%dp0%\\node.exe\" (SET \"_prog=%dp0%\\node.exe\")\r\nREM \"%dp0%\\package.json\"\r\n\"%_prog%\"  \"%dp0%\\node_modules\\@anthropic-ai\\claude-code\\cli.js\" %*\r\n",
    );
    assert_eq!(shim_target(&nvm), Some(cli));
    let local = tmp();
    let exe = local.path().join("pnpm").join("global").join("v11").join("pnpm.exe");
    write(&exe, "MZ");
    let shim = local.path().join("pnpm").join("bin").join("pnpm.cmd");
    write(&shim, "@GOTO #_undefined_# 2>NUL || TITLE %COMSPEC% & \"%~dp0\\..\\global\\v11\\pnpm.exe\"  %*\r\n");
    assert_eq!(shim_target(&shim), Some(exe));
    let tool = local.path().join("Tool.EXE");
    write(&tool, "MZ");
    let upper = local.path().join("upper.cmd");
    write(&upper, "\"%DP0%\\Tool.EXE\" %*\r\n");
    assert_eq!(shim_target(&upper), Some(tool), "the prefix and extension are read in any case");
    let nothing = local.path().join("nothing.cmd");
    write(&nothing, "\"%dp0%\\missing.exe\" %*\r\n\"%dp0%\\pnpm\\global\\v11\\pnpm.exed\" %*\r\n");
    assert_eq!(shim_target(&nothing), None, "a missing file and a longer extension are not targets");
}
