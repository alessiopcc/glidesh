mod common;

use glidesh::config::types::{ParamValue, ResolvedRunAs, RunAsMethod};
use glidesh::modules::file::FileModule;
use glidesh::modules::shell::ShellModule;
use glidesh::modules::{Module, ModuleParams, ModuleStatus};
use std::collections::HashMap;

/// Escalate to root via sudo, without a password (the test container's `deploy` user has
/// a NOPASSWD sudoers entry).
fn run_as_root() -> ResolvedRunAs {
    ResolvedRunAs {
        user: "root".to_string(),
        method: RunAsMethod::Sudo,
        password: None,
    }
}

#[tokio::test]
async fn test_run_as_sudo_runs_as_root() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let ssh = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&ssh).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&ssh, &os_info, &vars, false, run_as_root());

    let params = ModuleParams {
        resource_name: "id -un".to_string(),
        args: HashMap::new(),
    };

    let result = ShellModule.apply(&ctx, &params).await.unwrap();
    assert!(
        result.output.contains("root"),
        "escalated command should run as root, got: {}",
        result.output
    );
}

#[tokio::test]
async fn test_no_run_as_is_login_user() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let ssh = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&ssh).await;
    let vars = HashMap::new();
    let ctx = container.module_context(&ssh, &os_info, &vars, false);

    let params = ModuleParams {
        resource_name: "id -un".to_string(),
        args: HashMap::new(),
    };

    let result = ShellModule.apply(&ctx, &params).await.unwrap();
    assert!(
        result.output.contains("deploy"),
        "without run-as the command should run as the login user, got: {}",
        result.output
    );
}

#[tokio::test]
async fn test_run_as_file_upload_to_root_owned_dir() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"managed by glidesh").unwrap();

    let mut args = HashMap::new();
    args.insert(
        "src".to_string(),
        ParamValue::String(tmp.path().to_string_lossy().to_string()),
    );
    let params = ModuleParams {
        resource_name: "/etc/glidesh-runas-test.conf".to_string(),
        args,
    };

    // Validates the temp-upload + sudo-mv path for a destination the login user
    // cannot write directly.
    let result = FileModule.apply(&ctx, &params).await.unwrap();
    assert!(result.changed);

    let root = container.ssh_session().await;
    let content = root.exec("cat /etc/glidesh-runas-test.conf").await.unwrap();
    assert_eq!(content.stdout, "managed by glidesh");
    let owner = root
        .exec("stat -c %U /etc/glidesh-runas-test.conf")
        .await
        .unwrap();
    assert_eq!(
        owner.stdout.trim(),
        "root",
        "escalated upload should be owned by the run-as user"
    );
}

#[tokio::test]
async fn test_no_run_as_cannot_write_root_owned_dir() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context(&deploy, &os_info, &vars, false);

    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"should fail").unwrap();
    let mut args = HashMap::new();
    args.insert(
        "src".to_string(),
        ParamValue::String(tmp.path().to_string_lossy().to_string()),
    );
    let params = ModuleParams {
        resource_name: "/etc/glidesh-runas-denied.conf".to_string(),
        args,
    };

    let result = FileModule.apply(&ctx, &params).await;
    assert!(
        result.is_err(),
        "writing to a root-owned dir as deploy without run-as should fail"
    );
}

fn upload_params(src: &std::path::Path, dest: &str, extra: &[(&str, ParamValue)]) -> ModuleParams {
    let mut args = HashMap::new();
    args.insert(
        "src".to_string(),
        ParamValue::String(src.to_string_lossy().to_string()),
    );
    for (key, value) in extra {
        args.insert(key.to_string(), value.clone());
    }
    ModuleParams {
        resource_name: dest.to_string(),
        args,
    }
}

async fn stat(session: &glidesh::ssh::Session, path: &str) -> String {
    let out = session
        .exec(&format!("stat -c '%a %U:%G' {path}"))
        .await
        .unwrap();
    out.stdout.trim().to_string()
}

#[tokio::test]
async fn test_run_as_upload_of_a_new_file_gets_the_plain_upload_mode() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"new file").unwrap();
    let params = upload_params(tmp.path(), "/etc/glidesh-runas-new.conf", &[]);
    FileModule.apply(&ctx, &params).await.unwrap();

    // Staging goes through a `mktemp` file, which is 0600 and owned by the login
    // user's group; neither may leak into the result.
    let root = container.ssh_session().await;
    assert_eq!(
        stat(&root, "/etc/glidesh-runas-new.conf").await,
        "644 root:root"
    );
}

#[tokio::test]
async fn test_run_as_upload_keeps_the_replaced_files_owner_and_mode() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec(
        "printf old > /etc/glidesh-runas-kept.sh && \
         chown nobody:nogroup /etc/glidesh-runas-kept.sh && \
         chmod 0755 /etc/glidesh-runas-kept.sh",
    )
    .await
    .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"new").unwrap();
    let params = upload_params(tmp.path(), "/etc/glidesh-runas-kept.sh", &[]);
    let result = FileModule.apply(&ctx, &params).await.unwrap();
    assert!(result.changed);

    let content = root.exec("cat /etc/glidesh-runas-kept.sh").await.unwrap();
    assert_eq!(content.stdout, "new");
    assert_eq!(
        stat(&root, "/etc/glidesh-runas-kept.sh").await,
        "755 nobody:nogroup"
    );
}

#[tokio::test]
async fn test_run_as_upload_mode_still_wins_and_a_second_run_is_ok() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec(
        "printf old > /etc/glidesh-runas-mode.conf && chmod 0755 /etc/glidesh-runas-mode.conf",
    )
    .await
    .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"new").unwrap();
    let params = upload_params(
        tmp.path(),
        "/etc/glidesh-runas-mode.conf",
        &[("mode", ParamValue::String("0640".to_string()))],
    );
    FileModule.apply(&ctx, &params).await.unwrap();
    assert_eq!(
        stat(&root, "/etc/glidesh-runas-mode.conf").await,
        "640 root:root"
    );

    let status = FileModule.check(&ctx, &params).await.unwrap();
    assert!(
        matches!(status, ModuleStatus::Satisfied),
        "a second run should be ok, got {status:?}"
    );
}

#[tokio::test]
async fn test_run_as_recursive_upload_gets_the_plain_upload_modes() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    let src = tempfile::tempdir().unwrap();
    std::fs::create_dir(src.path().join("sub")).unwrap();
    std::fs::write(src.path().join("top.conf"), b"top").unwrap();
    std::fs::write(src.path().join("sub").join("inner.conf"), b"inner").unwrap();
    let params = upload_params(
        src.path(),
        "/etc/glidesh-runas-tree",
        &[("recurse", ParamValue::Bool(true))],
    );
    FileModule.apply(&ctx, &params).await.unwrap();

    let root = container.ssh_session().await;
    assert_eq!(
        stat(&root, "/etc/glidesh-runas-tree/top.conf").await,
        "644 root:root"
    );
    assert_eq!(
        stat(&root, "/etc/glidesh-runas-tree/sub/inner.conf").await,
        "644 root:root"
    );
    assert_eq!(
        stat(&root, "/etc/glidesh-runas-tree/sub").await,
        "755 root:root"
    );
}

#[tokio::test]
async fn test_run_as_upload_writes_through_a_symlink_destination() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec(
        "printf old > /etc/glidesh-runas-target.conf && \
         chmod 0640 /etc/glidesh-runas-target.conf && \
         ln -s /etc/glidesh-runas-target.conf /etc/glidesh-runas-link.conf",
    )
    .await
    .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"new").unwrap();
    let params = upload_params(tmp.path(), "/etc/glidesh-runas-link.conf", &[]);
    FileModule.apply(&ctx, &params).await.unwrap();

    // Moving over the link would leave a regular file with the link's own 0777 mode.
    let link = root
        .exec("test -L /etc/glidesh-runas-link.conf && echo link")
        .await
        .unwrap();
    assert_eq!(link.stdout.trim(), "link");
    let content = root
        .exec("cat /etc/glidesh-runas-target.conf")
        .await
        .unwrap();
    assert_eq!(content.stdout, "new");
    assert_eq!(
        stat(&root, "/etc/glidesh-runas-target.conf").await,
        "640 root:root"
    );
}

#[tokio::test]
async fn test_run_as_upload_of_a_new_file_takes_a_setgid_directorys_group() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec("mkdir -p /srv/glidesh-shared && chgrp nogroup /srv/glidesh-shared && chmod 2755 /srv/glidesh-shared")
        .await
        .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"shared").unwrap();
    let params = upload_params(tmp.path(), "/srv/glidesh-shared/new.conf", &[]);
    FileModule.apply(&ctx, &params).await.unwrap();

    assert_eq!(
        stat(&root, "/srv/glidesh-shared/new.conf").await,
        "644 root:nogroup"
    );
}

#[tokio::test]
async fn test_run_as_upload_keeps_a_setuid_mode_with_an_owner() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"#!/bin/sh\n").unwrap();
    let params = upload_params(
        tmp.path(),
        "/usr/local/bin/glidesh-setuid",
        &[
            ("owner", ParamValue::String("nobody".to_string())),
            ("mode", ParamValue::String("4755".to_string())),
        ],
    );
    FileModule.apply(&ctx, &params).await.unwrap();

    // chown clears setuid, so a mode applied before the owner would not survive.
    let root = container.ssh_session().await;
    assert_eq!(
        stat(&root, "/usr/local/bin/glidesh-setuid").await,
        "4755 nobody:root"
    );
}

#[tokio::test]
async fn test_run_as_upload_through_a_symlink_with_a_mode_is_ok_on_the_next_run() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec(
        "printf old > /etc/glidesh-runas-mtarget.conf && \
         ln -s /etc/glidesh-runas-mtarget.conf /etc/glidesh-runas-mlink.conf",
    )
    .await
    .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"new").unwrap();
    let params = upload_params(
        tmp.path(),
        "/etc/glidesh-runas-mlink.conf",
        &[
            ("owner", ParamValue::String("nobody".to_string())),
            ("mode", ParamValue::String("0640".to_string())),
        ],
    );
    FileModule.apply(&ctx, &params).await.unwrap();
    assert_eq!(
        stat(&root, "/etc/glidesh-runas-mtarget.conf").await,
        "640 nobody:root"
    );

    // The check must read the target, not the link's own 777 root:root.
    let status = FileModule.check(&ctx, &params).await.unwrap();
    assert!(
        matches!(status, ModuleStatus::Satisfied),
        "a second run should be ok, got {status:?}"
    );
}

#[tokio::test]
async fn test_run_as_upload_refuses_a_symlink_another_user_planted() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec(
        "printf secret > /etc/glidesh-runas-victim && chmod 0600 /etc/glidesh-runas-victim && \
         mkdir -p /srv/glidesh-links && \
         ln -s /etc/glidesh-runas-victim /srv/glidesh-links/app.conf && \
         chown -h nobody /srv/glidesh-links/app.conf",
    )
    .await
    .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"overwritten").unwrap();
    let params = upload_params(tmp.path(), "/srv/glidesh-links/app.conf", &[]);
    let err = FileModule.apply(&ctx, &params).await.unwrap_err();
    assert!(
        err.to_string().contains("nor the owner of its directory"),
        "unexpected error: {err}"
    );

    let content = root.exec("cat /etc/glidesh-runas-victim").await.unwrap();
    assert_eq!(content.stdout, "secret");
}

#[tokio::test]
async fn test_run_as_root_upload_without_a_mode_keeps_setuid() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec("printf old > /usr/local/bin/glidesh-suid && chmod 4755 /usr/local/bin/glidesh-suid")
        .await
        .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"new").unwrap();
    let params = upload_params(tmp.path(), "/usr/local/bin/glidesh-suid", &[]);
    FileModule.apply(&ctx, &params).await.unwrap();

    // The kernel clears setuid/setgid on a write only by a writer without CAP_FSETID;
    // root has it, so the in-place write keeps them.
    assert_eq!(
        stat(&root, "/usr/local/bin/glidesh-suid").await,
        "4755 root:root"
    );
}

#[tokio::test]
async fn test_run_as_upload_into_a_service_users_directory_works() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec("mkdir -p /srv/glidesh-www && chown www-data:www-data /srv/glidesh-www")
        .await
        .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    // Its owner is trusted, as the kernel trusts a directory's owner with its links.
    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"<h1>ok</h1>").unwrap();
    let params = upload_params(tmp.path(), "/srv/glidesh-www/index.html", &[]);
    FileModule.apply(&ctx, &params).await.unwrap();

    let content = root.exec("cat /srv/glidesh-www/index.html").await.unwrap();
    assert_eq!(content.stdout, "<h1>ok</h1>");
}

#[tokio::test]
async fn test_run_as_upload_into_a_group_writable_directory_is_refused() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec("mkdir -p /srv/glidesh-team && chgrp nogroup /srv/glidesh-team && chmod 0775 /srv/glidesh-team")
        .await
        .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"x").unwrap();
    let params = upload_params(tmp.path(), "/srv/glidesh-team/app.conf", &[]);
    let err = FileModule.apply(&ctx, &params).await.unwrap_err();
    assert!(
        err.to_string()
            .contains("other users can write to /srv/glidesh-team"),
        "unexpected error: {err}"
    );
    let exists = root
        .exec("test -e /srv/glidesh-team/app.conf && echo yes")
        .await
        .unwrap();
    assert_eq!(exists.stdout.trim(), "");
}

#[tokio::test]
async fn test_run_as_recursive_owner_does_not_follow_a_link_in_the_tree() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec(
        "printf secret > /etc/glidesh-rvictim && \
         mkdir -p /srv/glidesh-rtree/uploads && \
         ln -s /etc/glidesh-rvictim /srv/glidesh-rtree/uploads/evil",
    )
    .await
    .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    // The source has the link's path, with the content it already reads through the link,
    // so nothing is uploaded and only the attributes reach it.
    let src = tempfile::tempdir().unwrap();
    std::fs::write(src.path().join("app.conf"), b"app").unwrap();
    std::fs::create_dir(src.path().join("uploads")).unwrap();
    std::fs::write(src.path().join("uploads").join("evil"), b"secret").unwrap();
    let params = upload_params(
        src.path(),
        "/srv/glidesh-rtree",
        &[
            ("recurse", ParamValue::Bool(true)),
            ("owner", ParamValue::String("nobody".to_string())),
            ("file-mode", ParamValue::String("0600".to_string())),
        ],
    );
    FileModule.apply(&ctx, &params).await.unwrap();

    // `chown -h` changes the link itself; `chmod` skips it.
    assert_eq!(stat(&root, "/etc/glidesh-rvictim").await, "644 root:root");
    let link = root
        .exec("stat -c %U /srv/glidesh-rtree/uploads/evil")
        .await
        .unwrap();
    assert_eq!(link.stdout.trim(), "nobody");
    assert_eq!(
        stat(&root, "/srv/glidesh-rtree/app.conf").await,
        "600 nobody:root"
    );
    // The check compares the link's own owner and no mode, as the apply sets them.
    let status = FileModule.check(&ctx, &params).await.unwrap();
    assert!(
        matches!(status, ModuleStatus::Satisfied),
        "a second run should be ok, got {status:?}"
    );
}

#[tokio::test]
async fn test_run_as_diff_is_not_shown_for_a_path_others_could_redirect() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec(
        "mkdir -p /srv/glidesh-dteam && chgrp nogroup /srv/glidesh-dteam && \
         chmod 0775 /srv/glidesh-dteam && printf 'port=80\n' > /srv/glidesh-dteam/app.conf && \
         chmod 0644 /srv/glidesh-dteam/app.conf",
    )
    .await
    .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let mut ctx = container.module_context_run_as(&deploy, &os_info, &vars, true, run_as_root());
    ctx.diff = true;

    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"port=8080\n").unwrap();
    let params = upload_params(tmp.path(), "/srv/glidesh-dteam/app.conf", &[]);
    let status = FileModule.check(&ctx, &params).await.unwrap();
    let ModuleStatus::Pending { diff, .. } = status else {
        panic!("expected Pending, got {status:?}");
    };
    // A group member could swap the file for a link to a private one between the
    // world-readable check and the read.
    let diff = diff.unwrap();
    assert!(diff.contains("diff not shown"), "{diff}");
    assert!(diff.contains("other users can write"), "{diff}");
}

#[tokio::test]
async fn test_run_as_fetch_reads_a_root_only_file() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec("printf 'root only' > /etc/glidesh-fetch.conf && chmod 0600 /etc/glidesh-fetch.conf")
        .await
        .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    // Staged in /tmp, where fs.protected_regular (enabled by default under systemd)
    // refuses root an O_CREAT open of the login user's file; staging must not depend on it.
    let local = tempfile::tempdir().unwrap();
    let dest = local.path().join("fetched.conf");
    let mut args = HashMap::new();
    args.insert(
        "src".to_string(),
        ParamValue::String("/etc/glidesh-fetch.conf".to_string()),
    );
    args.insert("fetch".to_string(), ParamValue::Bool(true));
    let params = ModuleParams {
        resource_name: dest.to_string_lossy().to_string(),
        args,
    };
    FileModule.apply(&ctx, &params).await.unwrap();
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), "root only");

    let leftovers = deploy
        .exec("ls -d /tmp/glidesh.* 2>/dev/null | wc -l")
        .await
        .unwrap();
    assert_eq!(
        leftovers.stdout.trim(),
        "0",
        "the staging directory is removed"
    );
}

#[tokio::test]
async fn test_run_as_diff_of_a_root_owned_file_shows_its_content() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec("printf 'port=80\n' > /etc/glidesh-diff.conf && chmod 0644 /etc/glidesh-diff.conf")
        .await
        .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let mut ctx = container.module_context_run_as(&deploy, &os_info, &vars, true, run_as_root());
    ctx.diff = true;

    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"port=8080\n").unwrap();
    let params = upload_params(tmp.path(), "/etc/glidesh-diff.conf", &[]);
    let status = FileModule.check(&ctx, &params).await.unwrap();
    let ModuleStatus::Pending { diff, .. } = status else {
        panic!("expected Pending, got {status:?}");
    };
    let diff = diff.unwrap();
    assert!(diff.contains("-port=80"), "{diff}");
    assert!(diff.contains("+port=8080"), "{diff}");
}

#[tokio::test]
async fn test_run_as_recursive_owner_through_a_symlinked_destination() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec(
        "mkdir -p /srv/glidesh-realtree && ln -s /srv/glidesh-realtree /srv/glidesh-linktree",
    )
    .await
    .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    let src = tempfile::tempdir().unwrap();
    std::fs::create_dir(src.path().join("sub")).unwrap();
    std::fs::write(src.path().join("sub").join("app.conf"), b"app").unwrap();
    let params = upload_params(
        src.path(),
        "/srv/glidesh-linktree",
        &[
            ("recurse", ParamValue::Bool(true)),
            ("owner", ParamValue::String("nobody".to_string())),
        ],
    );
    FileModule.apply(&ctx, &params).await.unwrap();

    assert_eq!(
        stat(&root, "/srv/glidesh-realtree/sub/app.conf").await,
        "644 nobody:root"
    );
    let status = FileModule.check(&ctx, &params).await.unwrap();
    assert!(
        matches!(status, ModuleStatus::Satisfied),
        "a second run should be ok, got {status:?}"
    );
}

#[tokio::test]
async fn test_run_as_recursive_attributes_on_root_are_refused_before_uploading() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    let src = tempfile::tempdir().unwrap();
    std::fs::write(src.path().join("glidesh-root.conf"), b"x").unwrap();
    let params = upload_params(
        src.path(),
        "/",
        &[
            ("recurse", ParamValue::Bool(true)),
            ("owner", ParamValue::String("nobody".to_string())),
        ],
    );
    let err = FileModule.apply(&ctx, &params).await.unwrap_err();
    assert!(
        err.to_string().contains("recursively on /"),
        "unexpected error: {err}"
    );

    let root = container.ssh_session().await;
    let owner = root.exec("stat -c %U /").await.unwrap();
    assert_eq!(owner.stdout.trim(), "root");
    let uploaded = root
        .exec("test -e /glidesh-root.conf && echo yes")
        .await
        .unwrap();
    assert_eq!(uploaded.stdout.trim(), "");
}

#[tokio::test]
async fn test_run_as_recursive_attributes_on_an_alias_of_root_are_refused() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec("ln -s / /srv/glidesh-rootlink").await.unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    let src = tempfile::tempdir().unwrap();
    std::fs::write(src.path().join("glidesh-alias.conf"), b"x").unwrap();
    for dest in ["/tmp/..", "/.", "/srv/glidesh-rootlink"] {
        let params = upload_params(
            src.path(),
            dest,
            &[
                ("recurse", ParamValue::Bool(true)),
                ("mode", ParamValue::String("0700".to_string())),
            ],
        );
        let err = FileModule.apply(&ctx, &params).await.unwrap_err();
        assert!(
            err.to_string().contains("recursively on /"),
            "{dest}: unexpected error: {err}"
        );
    }

    assert_eq!(stat(&root, "/").await, "755 root:root");
    let uploaded = root
        .exec("test -e /glidesh-alias.conf && echo yes")
        .await
        .unwrap();
    assert_eq!(uploaded.stdout.trim(), "", "refused before uploading");
}

#[tokio::test]
async fn test_run_as_recursive_copy_to_root_without_attributes_works() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    let src = tempfile::tempdir().unwrap();
    std::fs::write(src.path().join("glidesh-top.conf"), b"top").unwrap();
    let params = upload_params(src.path(), "/", &[("recurse", ParamValue::Bool(true))]);
    FileModule.apply(&ctx, &params).await.unwrap();

    let root = container.ssh_session().await;
    let content = root.exec("cat /glidesh-top.conf").await.unwrap();
    assert_eq!(content.stdout, "top");
}

#[tokio::test]
async fn test_run_as_upload_through_a_symlinked_parent_trusts_the_real_directory_owner() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec(
        "mkdir -p /srv/glidesh-cfg && touch /srv/glidesh-cfg/real.conf && \
         ln -s /srv/glidesh-cfg/real.conf /srv/glidesh-cfg/app.conf && \
         chown -h www-data:www-data /srv/glidesh-cfg /srv/glidesh-cfg/real.conf \
         /srv/glidesh-cfg/app.conf && ln -s /srv/glidesh-cfg /srv/glidesh-current",
    )
    .await
    .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    // `app.conf` is www-data's link in www-data's directory, reached through root's link.
    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"cfg").unwrap();
    let params = upload_params(tmp.path(), "/srv/glidesh-current/app.conf", &[]);
    FileModule.apply(&ctx, &params).await.unwrap();

    let content = root.exec("cat /srv/glidesh-cfg/real.conf").await.unwrap();
    assert_eq!(content.stdout, "cfg");
}

fn run_as_app() -> ResolvedRunAs {
    ResolvedRunAs {
        user: "app".to_string(),
        method: RunAsMethod::Sudo,
        password: None,
    }
}

/// Content that `cat` must pass through untouched: NUL, invalid UTF-8, `\r`, and no
/// newline at the end.
const BINARY: &[u8] = b"\x00\xff\r\nline\nno newline at the end";

async fn hex_of(session: &glidesh::ssh::Session, path: &str) -> String {
    let out = session
        .exec(&format!("od -An -v -tx1 {path} | tr -d ' \\n'"))
        .await
        .unwrap();
    out.stdout.trim().to_string()
}

/// The modes of a file and a directory `app` creates itself through deploy's sudo: its
/// session's umask, `002` where pam_umask gives user-private groups one.
async fn app_creates(deploy: &glidesh::ssh::Session) -> (String, String) {
    let out = deploy
        .exec(
            "sudo -n -u app sh -c 'd=$(mktemp -d /srv/app/ref.XXXXXX) && : > \"$d/f\" && \
             mkdir \"$d/d\" && stat -c %a \"$d/f\" \"$d/d\"; rm -rf \"$d\"'",
        )
        .await
        .unwrap();
    let mut modes = out.stdout.split_whitespace().map(str::to_string);
    let file = modes.next().expect("the file mode");
    let dir = modes.next().expect("the directory mode");
    (file, dir)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[tokio::test]
async fn test_run_as_a_non_root_user_uploads_a_new_file() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_app());

    // `app` could not read a file deploy staged, so the content goes on its stdin.
    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), BINARY).unwrap();
    let params = upload_params(tmp.path(), "/srv/app/data.bin", &[]);
    let result = FileModule.apply(&ctx, &params).await.unwrap();
    assert!(result.changed);

    let root = container.ssh_session().await;
    assert_eq!(hex_of(&root, "/srv/app/data.bin").await, hex(BINARY));
    let (file, _) = app_creates(&deploy).await;
    assert_eq!(
        stat(&root, "/srv/app/data.bin").await,
        format!("{file} app:app")
    );
    let status = FileModule.check(&ctx, &params).await.unwrap();
    assert!(
        matches!(status, ModuleStatus::Satisfied),
        "a second run is ok, got {status:?}"
    );
    let leftovers = deploy
        .exec("ls -d /tmp/glidesh.* 2>/dev/null | wc -l")
        .await
        .unwrap();
    assert_eq!(leftovers.stdout.trim(), "0", "nothing is staged in /tmp");
}

#[tokio::test]
async fn test_run_as_a_non_root_user_keeps_the_replaced_files_mode() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec(
        "printf old > /srv/app/run.sh && chown app:app /srv/app/run.sh && \
         chmod 0750 /srv/app/run.sh",
    )
    .await
    .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_app());

    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"new").unwrap();
    let params = upload_params(tmp.path(), "/srv/app/run.sh", &[]);
    FileModule.apply(&ctx, &params).await.unwrap();

    let content = root.exec("cat /srv/app/run.sh").await.unwrap();
    assert_eq!(content.stdout, "new");
    assert_eq!(stat(&root, "/srv/app/run.sh").await, "750 app:app");
}

#[tokio::test]
async fn test_run_as_a_non_root_user_writes_through_its_symlink() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec(
        "printf old > /srv/app/real.conf && ln -s /srv/app/real.conf /srv/app/app.conf && \
         chown -h app:app /srv/app/real.conf /srv/app/app.conf",
    )
    .await
    .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_app());

    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"linked").unwrap();
    let params = upload_params(tmp.path(), "/srv/app/app.conf", &[]);
    FileModule.apply(&ctx, &params).await.unwrap();

    let content = root.exec("cat /srv/app/real.conf").await.unwrap();
    assert_eq!(content.stdout, "linked");
    let link = root.exec("test -L /srv/app/app.conf").await.unwrap();
    assert_eq!(link.exit_code, 0, "the link stays a link");
}

#[tokio::test]
async fn test_run_as_a_non_root_user_copies_a_tree() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_app());

    let src = tempfile::tempdir().unwrap();
    std::fs::create_dir(src.path().join("conf")).unwrap();
    std::fs::write(src.path().join("conf").join("a.conf"), b"a").unwrap();
    let params = upload_params(
        src.path(),
        "/srv/app/tree/",
        &[("recurse", ParamValue::Bool(true))],
    );
    FileModule.apply(&ctx, &params).await.unwrap();

    let root = container.ssh_session().await;
    let content = root.exec("cat /srv/app/tree/conf/a.conf").await.unwrap();
    assert_eq!(content.stdout, "a");
    let (file, dir) = app_creates(&deploy).await;
    assert_eq!(
        stat(&root, "/srv/app/tree/conf").await,
        format!("{dir} app:app")
    );
    assert_eq!(
        stat(&root, "/srv/app/tree/conf/a.conf").await,
        format!("{file} app:app")
    );
}

#[tokio::test]
async fn test_run_as_a_group_writable_directory_of_a_shared_group_is_refused() {
    skip_unless_integration!();

    // `app` is a private group until it lists another member.
    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec("install -d -o app -g app -m 0775 /srv/app/shared && usermod -aG app deploy")
        .await
        .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"x").unwrap();
    let params = upload_params(tmp.path(), "/srv/app/shared/app.conf", &[]);
    let err = FileModule.apply(&ctx, &params).await.unwrap_err();
    assert!(
        err.to_string()
            .contains("other users can write to /srv/app/shared"),
        "unexpected error: {err}"
    );
}

#[tokio::test]
async fn test_run_as_root_uploads_into_a_directory_of_the_owners_private_group() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec("install -d -o app -g app -m 0775 /srv/app/private")
        .await
        .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"x").unwrap();
    let params = upload_params(tmp.path(), "/srv/app/private/app.conf", &[]);
    FileModule.apply(&ctx, &params).await.unwrap();

    let content = root.exec("cat /srv/app/private/app.conf").await.unwrap();
    assert_eq!(content.stdout, "x");
}

#[tokio::test]
async fn test_run_as_a_non_root_user_fetches_and_diffs_its_own_files() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec(
        "printf 'port=80\\n' > /srv/app/private.conf && printf 'port=80\\n' > /srv/app/app.conf && \
         chown app:app /srv/app/private.conf /srv/app/app.conf && \
         chmod 0600 /srv/app/private.conf && chmod 0644 /srv/app/app.conf",
    )
    .await
    .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_app());

    // The staging file is deploy's and 0600, so `app` could never write it.
    let local = tempfile::tempdir().unwrap();
    let dest = local.path().join("fetched.conf");
    let mut args = HashMap::new();
    args.insert(
        "src".to_string(),
        ParamValue::String("/srv/app/private.conf".to_string()),
    );
    args.insert("fetch".to_string(), ParamValue::Bool(true));
    let params = ModuleParams {
        resource_name: dest.to_string_lossy().to_string(),
        args,
    };
    FileModule.apply(&ctx, &params).await.unwrap();
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), "port=80\n");

    let mut preview = container.module_context_run_as(&deploy, &os_info, &vars, true, run_as_app());
    preview.diff = true;
    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"port=8080\n").unwrap();
    let params = upload_params(tmp.path(), "/srv/app/app.conf", &[]);
    let status = FileModule.check(&preview, &params).await.unwrap();
    let ModuleStatus::Pending { diff, .. } = status else {
        panic!("expected Pending, got {status:?}");
    };
    let diff = diff.unwrap();
    assert!(diff.contains("-port=80"), "{diff}");
    assert!(diff.contains("+port=8080"), "{diff}");
}

fn ops_to_app(password: &str) -> ResolvedRunAs {
    ResolvedRunAs {
        user: "app".to_string(),
        method: RunAsMethod::Sudo,
        password: Some(password.to_string()),
    }
}

#[tokio::test]
async fn test_run_as_upload_with_a_sudo_password_writes_only_the_content() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    // Credentials cached for every later sudo (a global timestamp): `sudo -k` ignores
    // them, so sudo still prompts, and the password goes to sudo, never to the command.
    root.exec(
        "echo 'Defaults:ops log_input, timestamp_type=global' > /etc/sudoers.d/zz-log && \
         chmod 440 /etc/sudoers.d/zz-log",
    )
    .await
    .unwrap();
    let ops = container.ssh_session_as("ops").await;
    let cached = ops.exec("echo ops-pass | sudo -S -p '' -v").await.unwrap();
    assert_eq!(cached.exit_code, 0, "{}", cached.failure());
    let os_info = container.detect_os(&ops).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&ops, &os_info, &vars, false, ops_to_app("ops-pass"));

    // The password goes only when sudo prompts, the content only once the command is ready.
    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), BINARY).unwrap();
    let params = upload_params(tmp.path(), "/srv/app/sudo-pass.bin", &[]);
    FileModule.apply(&ctx, &params).await.unwrap();

    assert_eq!(hex_of(&root, "/srv/app/sudo-pass.bin").await, hex(BINARY));
    let logged = root
        .exec("find /var/log/sudo-io -name stdin -exec zcat -f {} + 2>/dev/null")
        .await
        .unwrap();
    assert!(
        logged.stdout.contains("no newline at the end"),
        "the upload went through the input log: {:?}",
        logged.stdout
    );
    assert!(
        !logged.stdout.contains("ops-pass"),
        "the password was logged"
    );
    let deploy = container.ssh_session_as("deploy").await;
    let (file, _) = app_creates(&deploy).await;
    assert_eq!(
        stat(&root, "/srv/app/sudo-pass.bin").await,
        format!("{file} app:app")
    );
}

#[tokio::test]
async fn test_run_as_a_sudo_password_answers_its_prompt_and_leaves_no_trace() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec(
        "echo 'Defaults:ops log_input' > /etc/sudoers.d/zz-log && chmod 440 /etc/sudoers.d/zz-log",
    )
    .await
    .unwrap();
    let ops = container.ssh_session_as("ops").await;
    let run_as = ops_to_app("ops-pass");

    // Markers and the prompt are removed from what the command printed, nothing added.
    let out = ops
        .exec_as("echo out; echo err >&2", Some(&run_as))
        .await
        .unwrap();
    assert_eq!(out.exit_code, 0, "{}", out.failure());
    assert_eq!(out.stdout, "out\n");
    assert_eq!(out.stderr, "err\n");

    let os_info = container.detect_os(&ops).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&ops, &os_info, &vars, false, run_as);
    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), BINARY).unwrap();
    let params = upload_params(tmp.path(), "/srv/app/prompted.bin", &[]);
    FileModule.apply(&ctx, &params).await.unwrap();

    assert_eq!(hex_of(&root, "/srv/app/prompted.bin").await, hex(BINARY));
    let logged = root
        .exec("find /var/log/sudo-io -name stdin -exec zcat -f {} + 2>/dev/null")
        .await
        .unwrap();
    assert!(
        logged.stdout.contains("no newline at the end"),
        "the upload went through the input log: {:?}",
        logged.stdout
    );
    assert!(
        !logged.stdout.contains("ops-pass"),
        "the password was logged"
    );
    let cached = ops.exec("sudo -n true").await.unwrap();
    assert_ne!(cached.exit_code, 0, "no sudo credentials are left cached");
}

#[tokio::test]
async fn test_run_as_a_wrong_sudo_password_fails_before_sending_the_content() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let ops = container.ssh_session_as("ops").await;
    let os_info = container.detect_os(&ops).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&ops, &os_info, &vars, false, ops_to_app("wrong"));

    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"never sent").unwrap();
    let params = upload_params(tmp.path(), "/srv/app/wrong-pass.conf", &[]);
    let err = FileModule.apply(&ctx, &params).await.unwrap_err();
    assert!(
        matches!(err, glidesh::error::GlideshError::RunAs { .. }),
        "a denied escalation, got {err}"
    );

    let root = container.ssh_session().await;
    let exists = root.exec("test -e /srv/app/wrong-pass.conf").await.unwrap();
    assert_ne!(exists.exit_code, 0, "nothing is written");
}

#[tokio::test]
async fn test_run_as_a_sudo_password_sudo_does_not_need_is_not_sent() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec(
        "echo 'Defaults:deploy log_input' > /etc/sudoers.d/zz-log && chmod 440 /etc/sudoers.d/zz-log",
    )
    .await
    .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    // deploy's sudo is NOPASSWD: a password sent anyway would reach the command's stdin,
    // which `log_input` records.
    let run_as = ResolvedRunAs {
        user: "app".to_string(),
        method: RunAsMethod::Sudo,
        password: Some("unused-pass".to_string()),
    };
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as);

    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), BINARY).unwrap();
    let params = upload_params(tmp.path(), "/srv/app/nopasswd.bin", &[]);
    FileModule.apply(&ctx, &params).await.unwrap();

    assert_eq!(hex_of(&root, "/srv/app/nopasswd.bin").await, hex(BINARY));
    let logged = root
        .exec("find /var/log/sudo-io -name stdin -exec zcat -f {} + 2>/dev/null")
        .await
        .unwrap();
    assert!(
        logged.stdout.contains("no newline at the end"),
        "the upload went through the input log: {:?}",
        logged.stdout
    );
    assert!(
        !logged.stdout.contains("unused-pass"),
        "the password was logged"
    );
}

/// Escalated, `prune` removes what only root may, and sets `dir-mode`/`file-mode` on the
/// source's paths through the same guard as uploads.
#[tokio::test]
async fn test_run_as_prune_and_modes_on_a_root_owned_tree() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let root = container.ssh_session().await;
    root.exec(
        "mkdir -p /srv/glidesh-escalated/old && touch /srv/glidesh-escalated/old/f /srv/glidesh-escalated/stray",
    )
    .await
    .unwrap();

    let deploy = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&deploy).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&deploy, &os_info, &vars, false, run_as_root());

    let src = tempfile::tempdir().unwrap();
    std::fs::create_dir(src.path().join("sub")).unwrap();
    std::fs::write(src.path().join("sub").join("app.conf"), b"app").unwrap();
    let params = upload_params(
        src.path(),
        "/srv/glidesh-escalated",
        &[
            ("recurse", ParamValue::Bool(true)),
            ("prune", ParamValue::Bool(true)),
            ("dir-mode", ParamValue::String("0750".to_string())),
            ("file-mode", ParamValue::String("0640".to_string())),
        ],
    );
    FileModule.apply(&ctx, &params).await.unwrap();

    let left = root
        .exec("cd /srv/glidesh-escalated && find . | sort")
        .await
        .unwrap();
    assert_eq!(left.stdout, ".\n./sub\n./sub/app.conf\n");
    assert_eq!(
        stat(&root, "/srv/glidesh-escalated/sub").await,
        "750 root:root"
    );
    assert_eq!(
        stat(&root, "/srv/glidesh-escalated/sub/app.conf").await,
        "640 root:root"
    );
    let status = FileModule.check(&ctx, &params).await.unwrap();
    assert!(
        matches!(status, ModuleStatus::Satisfied),
        "a second run should be ok, got {status:?}"
    );
}

/// sudo authenticates a user with an empty password through PAM (`nullok`) without a
/// prompt, so no password is needed even though the sudoers rule has no `NOPASSWD` (#70).
#[tokio::test]
async fn test_run_as_sudo_needs_no_password_when_pam_asks_for_none() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let ssh = container.ssh_session_as("keyonly").await;
    let out = ssh.exec_as("id -un", Some(&run_as_root())).await.unwrap();
    assert_eq!(out.exit_code, 0, "stderr: {}", out.stderr);
    assert_eq!(out.stdout.trim(), "root");
    assert_eq!(out.stderr, "", "the markers are removed");
}

/// Without a password, a sudo that prompts for one fails at once as a denied escalation.
#[tokio::test]
async fn test_run_as_sudo_that_prompts_without_a_password_fails_at_once() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let ops = container.ssh_session_as("ops").await;
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        ops.exec_as("id -un", Some(&run_as_root())),
    )
    .await
    .expect("sudo must not wait for a password nobody sends");
    let Err(err) = result else {
        panic!("sudo ran without its password");
    };
    assert!(
        matches!(err, glidesh::error::GlideshError::RunAs { .. }),
        "a denied escalation, got {err}"
    );
}

/// Once sudo let the command start, a denial's wording in the command's own output is not a
/// denied escalation: the task's `success_codes` decide.
#[tokio::test]
async fn test_run_as_a_commands_own_denial_text_is_not_a_denied_escalation() {
    skip_unless_integration!();

    let container = common::TestContainer::start();
    let ssh = container.ssh_session_as("deploy").await;
    let os_info = container.detect_os(&ssh).await;
    let vars = HashMap::new();
    let ctx = container.module_context_run_as(&ssh, &os_info, &vars, false, run_as_root());

    let mut args = HashMap::new();
    args.insert(
        "success_codes".to_string(),
        ParamValue::String("2".to_string()),
    );
    let params = ModuleParams {
        resource_name: "echo 'sudo: a password is required' >&2; exit 2".to_string(),
        args,
    };
    let result = ShellModule.apply(&ctx, &params).await.unwrap();
    assert_eq!(result.exit_code, 2);
}
