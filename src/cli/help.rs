//! Long `--help` text. It is written to be enough on its own — for people and AI agents
//! that read `--help` and never open the docs site. The example files are macros so the
//! help can embed them with `concat!` and the tests can parse exactly what is shown.

macro_rules! example_inventory {
    () => {
        r#"vars {
    ssh-key "~/.ssh/id_ed25519"
}
group "web" {
    vars {
        port "8080"
    }
    host "web-1" "10.0.0.1" user="deploy"
    host "web-2" "10.0.0.2" user="deploy" port=2222
}
host "db-1" "10.0.1.1""#
    };
}

macro_rules! example_plan {
    () => {
        r#"plan "deploy" {
    vars {
        app-dir "/opt/app"
    }
    step "Install" {
        package "nginx"
    }
    step "Configure" {
        file "/etc/nginx/conf.d/app.conf" src="files/app.conf" template=#true mode="0644"
    }
    step "Reload" subscribe="Configure" {
        systemd "nginx" state="restarted"
    }
}"#
    };
}

macro_rules! example_rescue {
    () => {
        r#"  step "Deploy" {
      shell "deploy.sh"
      rescue {
          shell "rollback.sh"
          file "/var/log/deploy-failure.txt" src="failure.txt" template=#true
      }
      always {
          shell "rm -f /tmp/deploy.lock"
      }
  }"#
    };
}

pub const TOP_LEVEL: &str = concat!(
    "\
glidesh connects to hosts over SSH and applies a plan to them. Nothing is installed on the
hosts and no state is kept between runs: every task checks the host first and changes only
what differs, so running a plan again is safe.

Two files, both in KDL (https://kdl.dev): an inventory lists the hosts, a plan lists the
steps to apply. Relative paths in a plan resolve from the plan file's directory.

inventory.kdl:
",
    example_inventory!(),
    "

plan.kdl:
",
    example_plan!(),
    "

Typical workflow:
  glidesh validate -i inventory.kdl -p plan.kdl         check the files; connects to nothing
  glidesh run -i inventory.kdl -p plan.kdl --dry-run --diff
                                                        show what would change, and how
  glidesh run -i inventory.kdl -p plan.kdl              apply it
  glidesh logs --last                                   read the last run's per-host log
  glidesh run --local -p plan.kdl                       apply it to this machine, no SSH
                                                        (a Dockerfile RUN, a workstation)

Non-interactive use (scripts, CI, agents):
  - `run` uses plain-text output when stdout is not a terminal; -T forces it.
  - Unknown host keys fail the connection: pass --accept-new-host-key to trust new hosts.
  - Encrypted secrets need a passphrase: set GLIDESH_SECRET_PASS or GLIDESH_SECRET_PASS_FILE.
  - Without --key, glidesh logs in through the SSH agent (SSH_AUTH_SOCK) when it holds a
    key, so no passphrase is needed. Otherwise an SSH key protected by a passphrase is
    unlocked with GLIDESH_KEY_PASS; at a terminal glidesh asks for it instead.
  - A plan's vars-prompt is answered with --var name=value; without a terminal, a prompt
    with no --var and no default fails the run before it connects, naming the fix.
  - `run` exits non-zero when any host failed; `validate` when any check failed, and with
    --strict when any check warned (an untemplated file with ${…} in it, for instance).

`glidesh run --help` documents plan syntax, variables, conditions and every module's
parameters. Each command's --help lists its flags.

With no command, glidesh opens the interactive console for ./inventory.kdl.
Docs: https://glidesh.netlify.app"
);

pub const RUN: &str = concat!(
    "\
Examples:
  glidesh run -i inventory.kdl -p plan.kdl
  glidesh run -i inventory.kdl -p plan.kdl -t web --dry-run --diff
  glidesh run -i inventory.kdl -p plan.kdl -t web-1,db:db-1 --serial 1 --max-fail 0
  glidesh run -i inventory.kdl -p plan.kdl --tags config --skip-tags slow
  glidesh run -i inventory.kdl -p plan.kdl --start-at-step \"Deploy app\"   # resume
  glidesh run -i inventory.kdl                  # each host runs the plan= its inventory names
  glidesh run -i inventory.kdl -p plan.kdl --var release=v1.4   # answer a vars-prompt
  glidesh run --host 10.0.0.5 -u deploy -p plan.kdl
  glidesh run --host 10.0.0.5 -u deploy -c uptime
  glidesh run --local -p plan.kdl              # this machine, no SSH: e.g. a Dockerfile RUN

PLAN SYNTAX
  plan \"<name>\" [run-as=\"root\"] {
      mode \"sync\"               sync (default): all hosts finish a step before any starts the
                                next; async: each host runs at its own pace
      serial 1 \"25%\"            roll out in batches of these sizes; the last one repeats
      max-fail \"10%\"            stop starting batches once more hosts than this have failed
      vars { name \"value\" }     defaults: the inventory's values override them
      vars-file \"vars.kdl\"      more variables, from a file of `name \"value\"` lines
      vars-prompt { release \"Release to deploy\" default=\"main\" }
                                variables asked for when the run starts (see PROMPTED
                                VARIABLES)
      include \"common.kdl\" [tags=\"a,b\"]
                                inline another plan's steps and variables here; tags=
                                adds those tags to every step it brings in (see TAGS)
      step \"<name>\" [attributes] { <tasks> [rescue { <tasks> }] [always { <tasks> }] }
  }
  Steps run in order; tasks in a step run in order. A step stops the host on failure,
  unless its rescue block handles it (see RESCUE AND ALWAYS).
  Step attributes:
    when=\"<condition>\"          skip the step unless the condition holds
    tags=\"web,deploy\"           select the step with --tags / --skip-tags (see TAGS)
    until=\"<command>\"           before the tasks, rerun the command on the host until it
                                exits 0 (see UNTIL); a step may be only a gate, no body
    loop=\"${var}\"               repeat for each line of var (or each row of a list
                                variable); the value is ${@item} (or ${@item.<field>})
    subscribe=\"<step>, <step>\"  when a named earlier step changed something, redo this step's
                                work (see SUBSCRIBE)
    run-as=\"root\" run-as-method=\"sudo|doas|su\"   escalate every task in the step
                                (file uploads, fetches and --diff reads with su work only for
                                run-as root or the login user; sudo and doas work for any user)
  Task: <module> \"<resource>\" [param=value ...] [{ param value ... }]
    Parameters go as attributes (state=\"absent\") or child nodes (state \"absent\").
    Lists: `ports \"80:80\" \"443:443\"` or a block of `- \"item\"` lines.
    Maps: a block of `key \"value\"` lines, e.g. environment { TZ \"UTC\" }.
    Booleans are #true / #false. Every task also accepts:
    when=\"<condition>\"          skip this task unless the condition holds
    register=\"var\"              store the task's trimmed output in ${var} for later steps
                                (a command run on a host keeps only the first and last
                                4 MiB of its output, so registering output over 8 MiB
                                fails the task)
    run-as=\"<user>\"             escalate this task only; run-as=\"\" opts out

VARIABLES
  ${name} expands in resources, parameters and `file` templates (template=#true). Sources,
  last wins: plan vars < secrets file < inventory global vars < group vars < host vars <
  vars-prompt answers. Plan vars are defaults: a host's inventory value replaces them
  (since glidesh 2.0; the plan's won before). `validate -i` and `run` warn about each plan
  var the inventory also sets for a host the plan runs on, naming the variable and scopes.
  Built in: ${@host.name} ${@host.address} ${@host.user} ${@host.port}
            ${@os.id} ${@os.version} ${@os.family} ${@os.pkg-manager} ${@os.init}
            ${@os.container-runtime} ${@os.nix-installed}
            ${@fact.hostname} ${@fact.kernel} ${@fact.arch} ${@fact.cpu.count}
            ${@fact.mem.total-mb} ${@fact.ip.default} (\"\" when the host cannot tell)
            ${@inventory.<host>.address|user|port|vars.<name>}
            ${@error.msg} ${@error.task} (in rescue and always blocks only)
  In `file` templates: ${for h in @group.web}${h.address}${endfor}, and loops over list
  variables. An undefined variable, or a field not on every item (${h.bogus}), fails the
  task; `validate` finds both in local templates, the group fields with -i.
  $${NAME} writes a literal ${NAME} (a shell's ${HOME}, a unit's ${MAINPID}), in templates
  and parameters alike; it is no reference.

PROMPTED VARIABLES (vars-prompt)
  vars-prompt {
      release \"Release to deploy\" default=\"main\"
      db-password \"Database password\" secret=#true
  }
  `glidesh run` asks for each one once, before connecting to any host; the answer is
  ${release}, and beats every other variable. An empty answer takes default=, which is a
  plan default like a vars entry: the inventory overrides it. secret=#true reads without
  echo and shows the value as *** in output and run logs; a non-empty secret answer needs
  at least 4 bytes (4 plain ASCII characters), or it could not be masked.
  --var NAME=VALUE answers one without asking (repeatable; a name the plan does not
  prompt for is an error). When stdin is not a terminal, a prompt without --var takes its
  default, or the run fails before connecting and names every missing --var.
  Only the plan you run may prompt: vars-prompt in an included plan is an error, as is a
  prompted name that is also in vars, or one starting with `-` or with `=` or whitespace
  (--var could not name it). Inventory plan= groups whose plans prompt for the same name share one answer; it
  keeps a default only if every plan gives the same one. --dry-run asks too; `validate`
  never asks.

CONDITIONS (when=)
  ${a} == value   ${a} != value   ${a}   defined ${a}   undefined ${a}   !term   x && y   x || y
  Comparisons are string equality; single-quote values with spaces. && binds tighter than
  ||; no parentheses. Example: when=\"${@os.family} == debian && defined ${port}\"

TAGS AND RESUMING
  --tags web,db        run only steps tagged web or db, plus steps tagged `always`
  --skip-tags slow     skip steps tagged slow; wins over --tags and `always`
  --start-at-step \"Deploy\"
                       resume a failed run: skip the steps before the step with this exact
                       name, except `always` ones; --tags/--skip-tags still apply. A plan=
                       without that step runs only its `always` steps
  A step left out is reported as skipped, does not trigger its subscribers, and leaves its
  register= variables undefined: tag a step that registers what others need `always`.
  A tag no step carries, or a step name no plan has, is an error, so a typo cannot silently
  run nothing.
  include \"x.kdl\" tags=\"db\" tags every step the include brings in, nested includes too.

UNTIL (wait for the host to be ready)
  step \"Wait for API\" until=\"curl -sf localhost:8080/health\" until-timeout=600 until-interval=5
  Defaults: until-timeout=300, until-interval=3 (seconds). Runs once per step, before its
  tasks and loop, after when= and tags. Timing out fails the host with the command's last
  output. Waiting is not a change: it never triggers subscribers. --dry-run checks once and
  never waits. Prefer it to a polling shell with retries=, which counts as a change.

RESCUE AND ALWAYS (handle a step's failure)
",
    example_rescue!(),
    "
  rescue runs only if the step failed: a task failed, its until= timed out, or its loop=
  variable is undefined (an error in its when= is not rescued). The step's tasks stop at
  the failure. If every rescue task succeeds, the failure is handled and the host goes on.
  always runs after the step and any rescue, whether or not they failed.
  Both run once per step, after its loop, not per item, and cannot use ${@item}.
  They can read ${@error.msg} (the error) and ${@error.task} (module 'resource'; empty when
  the step failed outside its tasks), with secrets shown as ***. Never put them in a shell
  command: they hold command output and would run as shell. Render them with a file
  template, as above, or test them in when=. A failed rescue or always fails the host. A
  rescue that does not run leaves its register= variables undefined. A step's changed
  status, which subscribe= reads, counts all three blocks. A skipped step skips all three.

SUBSCRIBE
  A step with subscribe= is triggered when a step it names changed something. Triggered:
    systemd state=restarted   restarts; untriggered it only keeps the unit running (a
                              handler). Without subscribe= it restarts on every run.
    systemd state=started     restarts, so a changed config is loaded
    container running         recreated; run-once runs again despite check=
    shell                     runs despite check=/creates=/removes= (check=\"true\" = run
                              only when triggered)
    other modules             nothing to redo: reported ok
  A triggered step that did something counts as changed and triggers its own subscribers.

MODULES (each checks the host first and changes only what differs)
  shell \"<command>\"           cmd=<string|list>  check=\"<cmd>\" (exit 0 = already done, skip)
                              retries= delay=<s> timeout=<s> success_codes=\"0,2\"
                              changed-when=#false|#true|\"<cmd>\"  login=#true
                              creates=\"<path>\" (skip once it exists)
                              removes=\"<path>\" (skip once it is gone)
                              Runs every time unless its guard (one of check=, creates=,
                              removes=) says the work is done.
                              Assertion: the condition in check=, a failing command
                              (`shell \"nginx -t\" check=\"nginx -t\"`): ok when it holds,
                              else the task fails (the host stops unless the step's
                              rescue succeeds); --dry-run shows it as would change.
                              Not in a subscribing step (triggered skips check=).
  file \"<dest>\"               src= (required)  template=#true  recurse=#true  fetch=#true
                              owner= group= mode=\"0644\"  diff=#false
                              Relative paths on this machine (src, a fetch's <dest>)
                              resolve from the plan file's directory, not the cwd.
                              Compares SHA256, then owner/group/mode. Without them a
                              replaced file keeps its owner/group/mode (run-as too), a
                              new one gets the umask mode (usually 0644).
                              With run-as, refuses a destination others could redirect:
                              a directory on its path writable by others or by a group
                              other than root's or a trusted user's private group
                              (sticky /tmp only above an existing dir:
                              /tmp/app/x, not /tmp/x), or a symlink owned by neither
                              root, the run-as or login user, nor its directory's owner.
                              With recurse=#true: dir-mode= file-mode= (mode= sets
                              the kind without its own), exclude { - \".git\"; - \"*.log\" }
                              (no `/`: a name at any depth; with `/`: from src; * ? **),
                              prune=#true removes host paths under <dest> the source
                              lacks, less excluded ones; the check lists them first;
                              refused for an empty source, a symlink or a <dest> less
                              than two directories deep.
                              Attributes apply to the source's paths only.
  package \"<name>\"            state=present|absent (apt, dnf, yum, pacman, apk, zypper, nix)
  user \"<name>\"               uid= shell= homedir= groups=\"a,b\" state=present|absent
                              homedir= on an existing user repoints it; files stay
  systemd \"<unit>\"            state=started|stopped|restarted  enabled=#true|#false
                              command= (creates the unit) description= user= group=
                              working-dir= restart-policy= type= after= wanted-by=
                              environment { K \"V\" }
  container \"<name>\"          image= state=running|stopped|absent|run-once  runtime=docker|podman
                              ports volumes environment labels network command entrypoint
                              restart pull user workdir gpus devices memory cpus
                              cap-add cap-drop security-opt extra-args healthcheck { }
                              wait=healthy|running ready-cmd= wait-timeout= (and more)
                              Recreated only when a parameter changed: the hash of all of
                              them is kept in the sh.glide.param-hash label. A stopped
                              container that still matches is started.
  disk \"<device>\"             fs= (required) mount= (required) opts= force=#true
                              state=mounted|unmounted|absent
  nix \"<package>\"             action=install|shell|build|channel|flake-update|gc
                              state= profile= packages= url= update= install=#true
                              out-link= input= older-than=
  host \"<label>\"              cmd= on=\"<inventory host>\" login=#true -- runs once for all
                              hosts, on the controller or on one host, and shares register=
                              with every host
  external \"<plugin>\" \"<res>\" a plugin from ./modules/ or ~/.glidesh/modules/
  Any other parameter on a built-in module is an error, which `validate` reports and `run`
  reports before it connects, listing the module's parameters. A plugin takes any.

PREVIEW AND OUTPUT
  --dry-run runs every check and nothing else; each task reports `ok` or `would change`
  with the reason. --diff adds the detail: a unified diff of file content, the container
  parameters that changed. Probes still run in a preview: shell check= commands, container
  readiness gates. A plan run without the TUI (--no-tui, or no terminal) starts each line
  about one host with `[<host>]`, the inventory host name, however the plan was chosen
  (with --host, the address given). Before the run each plan is announced once; a plan= on
  a group, or on a host in a group, names that group:
  `Plan 'deploy' on group 'web' (2 hosts)`. With -p it is `Plan 'deploy' (2 hosts)`.
  Each host's log is kept under ~/.glidesh/runs/ (see `glidesh logs`).
  `run --host <addr> --command` prints the command's output as is, as does
  `glidesh console -t <target> -c` on one host; on several it prefixes each line with
  `[<host>]`.
  Exit status is non-zero when any host failed or a rolling run stopped early.

SSH
  The key is --key, else the inventory's ssh-key variable, used alone. Without either,
  glidesh logs in through the SSH agent when one holds a key (SSH_AUTH_SOCK; on Windows
  also the OpenSSH agent pipe or Pageant), offering each of its keys, on jump hosts too;
  --no-agent skips it. Else the key is ~/.ssh/id_ed25519. A key protected by a passphrase
  is unlocked with $GLIDESH_KEY_PASS, else asked for once at a terminal (three tries);
  without either the run fails before connecting. Host
  keys are checked against ~/.ssh/known_hosts. Hosts behind a bastion use an inventory node
  `jump \"<addr>\" user=\"<user>\" port=<port>` (user and port optional: the host's user,
  port 22): at the top level for every host, in a group, or in a host; the most specific
  wins, and `jump #false` in a group or host connects to it directly.

LOCAL HOSTS
  `run --local -p plan.kdl` applies the plan to the machine running glidesh, as host
  `local`, without SSH: no server, key or agent is needed, so it works in a Dockerfile
  `RUN` step. In an inventory, `host \"<name>\" local=#true` is such a host: it takes no
  address, `user`, `port` or `jump` (a group's jump does not apply), and runs beside SSH
  hosts. Commands run in `sh -c` as the user running glidesh, from their home directory,
  without glidesh's GLIDESH_* variables and SSH_AUTH_SOCK; ${@host.address} is localhost,
  ${@host.user} that user, ${@host.port} 0. run-as works with sudo and doas, not su (it
  needs a terminal). Linux and macOS only.

Docs: https://glidesh.netlify.app/cli/#glidesh-run"
);

#[cfg(test)]
mod tests {
    /// The examples in `glidesh --help` are what an agent will copy; they must parse.
    #[test]
    fn the_help_examples_parse() {
        glidesh::config::parse_inventory(example_inventory!()).unwrap();
        glidesh::config::parse_plan(example_plan!()).unwrap();
    }

    #[test]
    fn the_rescue_example_parses() {
        let plan = format!("plan \"p\" {{\n{}\n}}", example_rescue!());
        let plan = glidesh::config::parse_plan(&plan).unwrap();
        let step = plan.steps()[0];
        assert_eq!((step.rescue.len(), step.always.len()), (2, 1));
    }

    #[test]
    fn the_help_states_the_output_limit() {
        let mib = glidesh::ssh::connection::OUTPUT_LIMIT / (1024 * 1024);
        assert!(super::RUN.contains(&format!("output over {mib} MiB")));
        assert!(super::RUN.contains(&format!("{} MiB of its output", mib / 2)));
    }
}
