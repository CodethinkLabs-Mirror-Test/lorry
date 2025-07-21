# 1.2.0 (https://gitlab.com/CodethinkLabs/lorry/lorry2/compare/v1.1.0...v1.2.0) (2024-04-03)

### Features

* Add error metrics to the controller. ([276fd8ed](https://gitlab.com/CodethinkLabs/lorry/lorry2/commit/276fd8edc725139ded499c78ea247d67cab987ff))

# 1.1.0 (https://gitlab.com/CodethinkLabs/lorry/lorry2/compare/v1.0.1...v1.1.0) (2024-03-25)

### Bug Fixes

* Update log-level to properly configure lorry-controller ([171103d](https://gitlab.com/CodethinkLabs/lorry/lorry2/commit/171103db35ff4f13b9bcde7562fb04c0615ad25b))
* raw_file_import: improve error messaging ([88c3e1e](https://gitlab.com/CodethinkLabs/lorry/lorry2/commit/88c3e1eb6f345cedda3b6923db8ef335deb045c7))
* update the configs in the docker compose example ([d05132f](https://gitlab.com/CodethinkLabs/lorry/lorry2/commit/d05132fb72fe8c9949b0202a682d283247a8b977))

### Features

* add support for mirroring git repos with lfs objects ([38af94e](https://gitlab.com/CodethinkLabs/lorry/lorry2/commit/38af94e3f139b359f22689ffffd9215e7729e348)), closes #72 (https://gitlab.com/CodethinkLabs/lorry/lorry2/issues/72)

## 1.0.1 (https://gitlab.com/CodethinkLabs/lorry/lorry2/compare/v1.0.0...v1.0.1) (2024-03-19)

### Bug Fixes

* strip leading `v` from docker image tags ([1351cd6](https://gitlab.com/CodethinkLabs/lorry/lorry2/commit/1351cd669b3c58f7853cc6eab3bca3244803563a))
* improve helm chart naming ([4a25511](https://gitlab.com/CodethinkLabs/lorry/lorry2/commit/4a25511ec5fc3ecefd767f28fe334de0605551dc))

# 1.0.0 (2024-03-18)


### Summary

* This is the first release of Lorry after the rewrite to Rust
* Some Lorry features which had little to no uptake by users have been dropped:
    * Cascading configuration files
    * Bundling or tarball-ing of mirrors
    * Support for upstreams which are not git or raw files
* If you are moving from lorry 1, please see the migration guide
  at https://gitlab.com/CodethinkLabs/lorry/lorry2#migration-from-lorry-1

# 2.0.0 (2024-10-30)

This is the first release of Lorry 2.0 which has been mostly re-written from
the ground up. More details can be found at [lorry.software](https://lorry.software).

### Notable Features

* Replaced distributed architecture with a monolithic thread based system
* Re-wrote the work directory to use a single on-disk copy of bare git repositories
* Re-wrote raw-file support entirely and added SHA256SUM verficiation
* Added individual ref monitoring
* Added a glob based "negative" refspec field for ignoring refs
* Made the git binary configurable
* Introduced limited support for using libgit2 for cloing operations
* Added 10s of new tests
* Added a standalone Git server for testing purposes
* Cleaned up Gitlab CI considerably
* Added linter support for Lorry
* Fixed leakage of sensitive Gitlab tokens
* Added a new UI interface
* Added various Prometheus alerting implementations
* Various database schema/design improvements

# 2.0.1 (2024-11-29)

No new functionality but updates the build image to use Rust 1.82.0.

# 2.1.0 (2025-02-06)

New release of Lorry with several months of work. Going forward we will be
switching to a bi-weekly release cycle as development work increases.

### Notable Features

Notable improvements include:

Pagination for all iterable UI items
SMTP Notifications
Refspec parsing improvements
Lots of code cleanup
New Failed Lorry UI
Validation of Lorry path names

### New Contributors

New contributors (Welcome!):

George @Tikooh
Harry Hudson (@harryhudson)

# 2.2.0 (2025-03-12)

### Notable Features

Some highlights include:

Selective ref pulling

	Previously Lorry would pull all sources from remotes and selectively track
	refs into it's downstream repository. Now Lorry pulls exactly what is
	requested of it in the configuration.

Maintenance jobs

	Lorry now runs git-fsck and git-gc periodically which will clean up temporary
	files, optimize disk usage, and perform consistency checking on all mirrors.

The main Lorry controller file will now load from any of the following files:

lorry-controller.conf
lorry-controller.json
lorry-controller.yml
lorry-controller.yaml

Several new tests have been added and e2e tests have been completely
revamped and now run considerably faster.

Various SQLite query improvements making database calls much faster and less
likely to cause locking issues.

New benchmarking tools that help facilitate testing huge volumes (10k+) of
mirrors.

### Deprecation Notices

Deprecation notices:

The following config flags are now deprecated in Lorry and will be removed in
a future release:

	configuration-directory
	confgit-url
	confgit-branch
	confgit-update-period

You should update your config to use the new [config-source] field which you
can find documentation for here: https://lorry.software/configuration.html

# 2.2.1 (2025-03-14)

This is a maintenance release that fixes package versions picked up by our CI after release of v2.2.0.

This release contains no changes to the behaviour of lorry.

# 2.3.0 (2025-04-02)

### Notable Features

This release contains various changes to configuration
options that lorry uses to configure downstream (many
of those changes are made in preparation for reenabling of local
downstream), as well as changes to e2e tests, cleanup in the database,
multiarch Docker images and fixes to token leaks in logs and web UI.

### Deprecation Notices

Config fields `hostname`, `username`, `insecure`,
`gitlab-private-token` and `gitlab-private-token-file` are deprecated
in favor of a `[downstream]` block of `kind = "gitlab"`. Make sure
your config looks like this:

```
[downstream]
kind = "gitlab"
hostname = "localhost:9999"
username = "Oauth2"
gitlab-insecure-http = false
gitlab-private-token = "super-secret"
```

You can find documentation for configuration here:
https://lorry.software/configuration.html

# 2.4.0 (2025-04-22)

Two main changes to this release are:
- Local downstream

It is now possible to set a location on disk for lorry to mirror to. You
can configure it by setting
```
[downstream]
kind = "local"
base-dir = "./mirrors"
```
in your configuration.

- Database refactor

This change also contains some tweaks to the lorry database schema to
make it more lean and reliable

# 2.4.1 (2025-04-22)

2.4.0 introduced a regression in how lorry selects tokens when both
confgit token and a regular gitlab otken are supplied. This release
fixes that regression.

b8bb375 Lorry 2.4.1 preparation
1330da3 Fix confgit token override

## 2.5.0 (2025-05-06)

The notable changes in v2.5.0 are:
- Empty directories are now cleaned up correctly when working with raw files.
Previously, if was possible to "trick" lorry into considering a mirror successful
if the last part of the path matches the filename. This has been fixed now.
- Notification threshold fix. Notifications now work correctly.
Keep in mind, that deploying this change will wipe all the current (likely broken)
notification failure counts, which means that there will be issued a one-time notification
for all broken mirrors after startup.
- ls-remote and set-head git operation now can be performed via the git binary.
- The confgit token (if set through confgit) should now be set via the `[config-source]`
configuration block. The old `gitlab-private-confgit-token{-file}` works, but is deprecated.

## 2.6.0 (2025-06-06)

Lorry 2.6.0 containes several changes, including:
- Internal changes, such as refactors to backoff mechanisms, testing frameworks, dependency updates
- Email notifications on local downstreams
- Updates to logging set up (log lines now refer to mirrors they're performing)
- A version flag
- Consistent way that lorry set the destinations for the raw file mirrors (see
https://gitlab.com/CodethinkLabs/lorry/lorry2/-/issues/208)

## 2.6.1

Lorry 2.6.1 contains no changes other than a fix to the version of rust that is used to build the container.

## 2.7.0

Lorry 2.7.0 introduces several key changes, including:
- New distributed configuration format! Lorry now supports multiple configuration formats. Refer to the
configuration example to see how to set an array of configuration sources and how they are resolved.
This is not a breaking change as old configuration sources should still be supported.
- New lints for missing ref patterns
- Better handling of failed connections
- Various improvements to tests
