---
title: user
description: Manage system users and group membership.
---

The `user` module creates, modifies, or deletes system users.

## Usage

```kdl
user "appuser" {
    uid 1001
    groups "docker" "www-data"
    shell "/bin/bash"
    homedir "/srv/appuser"
    state "present"
}

user "olduser" {
    state "absent"
}
```

## Parameters

| Parameter | Type | Description |
|-----------|------|-------------|
| *(positional)* | string | Username |
| `uid` | integer | Numeric user ID |
| `groups` | string or list | Supplementary groups: `groups "docker" "sudo"`, a `-` list block, or `groups="docker,sudo"` |
| `shell` | string | Login shell |
| `homedir` | string | Home directory, an absolute path — see [Home directory](#home-directory) |
| `state` | string | `"present"` (default) or `"absent"` |

## Idempotency

The module queries user properties (`id`, `getent`) and compares them against the desired state. Only mismatched properties are modified. If the user already exists with the correct uid, shell, homedir, and groups, no action is taken.

Every module's rules side by side: [Idempotency & Drift](/concepts/idempotency/).

## Home directory

A new user's home is created at `homedir` (`useradd -d … -m`), or at the system default
without it. For a user that already exists, `homedir` only changes where the account points
(`usermod -d`): the files in the old home stay there, and the new directory is not created.
Move or create them in a step of their own.

## Example

```kdl
step "Create deploy users" {
    user "deploy" {
        uid 1000
        groups "docker" "sudo"
        shell "/bin/bash"
        homedir "/srv/deploy"
        state "present"
    }

    user "monitoring" {
        uid 1001
        groups "docker"
        shell "/bin/bash"
        state "present"
    }
}
```
