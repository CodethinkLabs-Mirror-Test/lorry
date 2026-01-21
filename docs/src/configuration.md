# Server Configuration

Server configuration is specified by a TOML file from the file system. It can
be specified via `lorry --config <PATH>`.

## Private Token

The private token used for basic authentication in Git pushes and forge API
calls can be specified either in the configuration file as `private-token =
gplat-ABC` under the `downstream` stanza, or as an environment variable. If both
the configuration file and environment are set the environment variable will
take preference. In addition, one can use the `private-token-file` option to
specify a filepath from which to read a token.

The name of the overriding environment variable depends on what downstream you are
mirroring to. If you are mirroring to a Gitlab instance, it is called `LORRY_GITLAB_PRIVATE_TOKEN`,
while if you are mirroring to GitHub, it is called `LORRY_GITHUB_PRIVATE_TOKEN`.

### Configuration Sources

Lorry supports loading mirror configuration from one or more sources. A
configuration source may be either a directory on disk or a remote Git
repository. Below is an example of loading two sources from different
Git repositories.

```toml
[[config-source]]
kind = "repository"
url = "http://localhost:9999/root/mirror-cfg-1"

[[config-source]]
kind = "repository"
url = "http://localhost:9999/root/mirror-cfg-2"
```

In the example above the last configuration `mirror-cfg-2` will take precedence
if there are duplicate lorries in both repositories. For example if
`mirror-cfg-1` contains a configuration for `lorry/example/mirror` and
`mirror-cfg-2` also contains a configuration for `lorry/example/mirror`, then the
last configuration will be used.

#### Credentials

Configuration sources support loading credentials for remote Git repositories
in a number of ways. You may specify them directly in your configuration
source such as:

```toml
[[config-source]]
kind = "repository"
url = "http://localhost:9999/root/mirror-cfg-1"
# A hard coded token in the configuration source
# confgit-token = "glpat-..."
# Or loading the token from a file.
# confgit-token-file = ".confgit-token"
```

If you want to load the token from an environment variable you may define
a single global variable with `LORRY_GITLAB_PRIVATE_CONFGIT_TOKEN` or you
can specify different tokens for each source with 
`LORRY_GITLAB_PRIVATE_CONFGIT_TOKEN_$N` where `$N` is the index of the
configuration source.

## Notes on Threading 

Lorry is a multi-threaded server process that will map blocking git clone
operations onto each available thread the server has configured. By default
the server will spawn as many clone operations as it has cores available which
is a reasonable default. Note that when using the Git binary for fetch and push
operations that it has its own concept of concurrency. If 8 threads are 
available on a Lorry host it is recommended to configure the git binary to use
only a single thread.

For example:

```
n-threads = 8
[clone]
engine = GitBinary
n-threads = 1
```

## Downstream Type

The table below describes features available to each Lorry Downstream type:

| Downstream | Git                  | Raw Files  | Remote Confgit      | SMTP                  |
|------------|----------------------|------------|---------------------|-----------------------|
| Local      | ✅                   | ❌         | ✅ Secure HTTP only | ✅                    |
| Gitlab     | ✅ LFS unsupported   | ✅         | ✅                  | ✅                    |
| GitHub     | ✅ LFS unsupported   | ❌ (untested) | ✅               | ❌ (untested)         |

Downstream settings are configurable from the lorry controller.

```toml - Local
[downstream]
kind = "local"
base-dir = "./mirrors"
```

```toml - Gitlab
[downstream]
kind = "gitlab"
username = "oauth2"
hostname = "127.0.0.1:9999"
insecure-http = true
private-token = "GPLAT..."
private-token-file = ".token"
```

```toml - GitHub
[downstream]
kind = "gitlab"
username = "my_bot"
private-token = "GPLAT..."
private-token-file = ".token"
private = false
```

## Annotated Example

An annotated file is provided below.

```toml - Annotated Example
# Path to a SQLite database that is used to schedule mirroring operations and
# store historical information.
statedb = "./db/lorries.sqlite"

# Path to where Git repositories and raw-file assets will be stored on disk.
# NOTE that this directory is safe to delete however doing so will require that
# the mirrors be re-created causing extra CPU and network utilization.
working-area = "./workd"

# The maximum number of redirections Lorry should follow when resolving
# raw-file mirrors.
maximum-redirects = 1


# The version of HTTP Lorry uses when cloning with Git binary. Note that
# git only accepts HTTP/1.1 and HTTP/2. If unspecified, the default http
# version configuration depends on libcurl. Libgit2 does not support
# HTTP version configuration.
# http-version = "HTTP/2"


# The number of threads that Lorry will spawn to mirror individual
# repositories. It will default to the number of cores available on the
# currently running system.
# n-threads = 8

# Depth of lorry namespaces to expose via Prometheus metrics
namespace_depth = 4


# The number of seconds between git maintenance operations.
# Default = 86400 (1 day). NOTE that this value should always be higher than
# the longest duration you have between a mirror operation.
# maintenance-interval-secs = 86400

# If sha256sums are required for all raw file mirrors.
# sha256sums-required = true

# The port that Lorry should listen to for incoming network connections on.
port = 3000

# The number of seconds to wait until each configuration source is polled.
# Default value is 2 minutes
# configuration-update-period = "PT2M"

# Logging provides event-based diagnostics for Lorry.
[logging]
# Logging level
# ERROR | WARN | INFO | DEBUG | TRACE
level = "INFO"

# GitConfig is used to update values in the Lorry global git configuration.
[git-config]
# Username which should be configured for automated commits of Lorry raw-file
# mirrors. This name will show up in the Git log. and configures the
# git user.name field.
username = "Lorry"
# Email used for automated commits of Lorry raw-file mirrors. This email
# sets the git user.email field in the git config.
email = "lorry@example.org"
# An optional path to a program which will return authentication credentials
# for Git push operations.
askpass-program = "./contrib/lorry-askpass"
# An optional path to the gitconfig configuration file to use during commands
# where Lorry shells out to the git binary such as fetch operations when
# engine = GitBinary. Lorry will dynamically modify this file changing settings
# that are required for its normal operation but will not clobber it.
# config-path = "/etc/lorry/.gitconfig"
# A path to the git [credential file](https://git-scm.com/docs/git-credential-store)
# that stores passwords in plaintext. This defaults to not having a credential helper
# Example of using GitLab access token through https without additional settings:
# https://oauth2:glpat-<CHANGE_TO_PAT>@<HOST_NAME>
# credentials-file = "./.gitcredentials"

# ConfigSource is the location that Lorry loads configuration files from. It can
# either be a remote git repository or a directory on your file system
[[config-source]]
# directory | repository
kind = "local"
# Path on disk to a directory of Lorry configuration
path = "./example"

# Or you can specify a Git repository, Lorry will clone the sources into your
# working directory called $working-dir/$hostname[:port][/path]
# [[config-source]]
# kind = "repository"
# # URL to clone your repository from, it will check out the sources into
# url = "https://127.0.0.1:9999/root/config.git"
# Timeout allocated for retrying the connection to a remote confgit
# connection-timeout = "PT5S"
# Branch to checkout in your working directory
# branch = "main"
# A separate token that is used to access the remote configuration, will fall back
# to the downstream token if not defined
# confgit-token = "glpat-..."
# or, alternatively, a file that contains a gitlab token, will fall back to the
# token file in the downstream config
# confgit-token-file = ".confgit-token"
# If you are using a local downstream, one of the two confgit-token
# configurations must be specified.
# NOTE that tokens are optional as your configuration source may not require
# authentication at all.

# Example of merging two repositories together

# [[config-source]]
# kind = "repository"
# url = "http://localhost:9999/root/mirror-cfg-1"
#
# [[config-source]]
# kind = "repository"
# url = "http://localhost:9999/root/mirror-cfg-2"

# To configure lorry using a local downstream these fields are required.
# Raw-files are currently unsupported for local downstreams.
# [downstream]
# kind = "local"
# The directory that Lorry will mirror to on disk when using a local downstream.
# This directory must exist.
# base-dir = "./mirrors"


# If you are configuring Lorry to use a Gitlab downstream you should apply these
[downstream]
kind = "gitlab"
# An optional username that is used as part of basic authentication on the
# downstream Git mirror.
username = "oauth2"
# Hostname of the downstream mirror and optional port number. NOTE that
# scheme e.g. https:// should not be included here.
hostname = "127.0.0.1:9999"
# If calls to the Gitlab API can be done over insecure HTTP. Not recommended
# for production settings.
insecure-http = true
# Gitlab private token string
# private-token = "GPLAT..."
# Optional path to a gitlab GPLAT token file
# private-token-file = ".token"
#
# Lorry prioritises private token sources in this order:
# Environment Variable (LORRY_GITLAB_PRIVATE_TOKEN) -> Config (private-token)
# -> Config (private-token-file).
#
# If both private-token and private-token-file are specified Lorry will
# use the configuration private-token.

# Git clone related configuration
[clone]
# The engine to use for cloning, remote connections (and fetching) operations.
# This setting can either be GitBinary or Libgit2. NOTE that using the
# Git Binary for cloning large repositories has considerably better performance
# than using the libgit2 bindings. Some self-hosted git servers do not support
# libgit2 bindings.
engine = "GitBinary"

# The number of threads to use for cloning remote repositories. NOTE that this
# settings only affect cloning when the GitBinary is in use. Libgit2 does not
# support multi-threaded operations. Due to Lorry being multi-threaded "1" is
# typically a good setting here because several concurrent clone operations
# can degrade performance considerably.
n-threads = 1

# Optional configuration for sending SMTP notifications on Failures and Ref
# errors during mirroring operations. If not configured no notifications will
# be sent.
# [smtp]
# # # STARTTLS enabled SMTP endpoint
# endpoint = "127.0.0.1"
# # # Port used to communicate over SMTP with
# port = 2525
# # Supports: None | Starttls | Required
# # Starttls    # Starttls required
# # Required    # Connection 100% over TLS
# # None        # Insecure
# security = "None"
# # SMTP Username
# # username = "lorry"
# # SMTP Password, if not specified LORRY_SMTP_PASSWORD will be loaded from the
# # environment of the Lorry process.
# # password = "supersecure11!"
# # Base URL used to construct links to a Lorry instance which might be running
# # from behind a reverse proxy. E.g.
# # https://lorry.production.example.com/jobs/<jobid>
# # If not specified it will default to:
# # Local downstream: constructed from your port configuration
# # Gitlab downstream: constructed from your hostname configuration
# base-url = "http://127.0.0.1:3000"
# # MAIL FROM address used when sending SMTP notifications
# from-address = "lorry@example.org"
# # Set threshold of failed runs before a notification is set. This is done to
# # prevent notification spam of larger configs by allowing n reruns of the
# # mirror to fail before sending notification. (Default is 3)
# alert-threshold = 1
# # Batching mode for email notifications:
# # - "None": Send individual emails for each notification
# # - "PerGroup": Batch notifications by alert group (default, original behavior)
# # - "PerForge": Batch notifications by forge hostname within each alert group
# batching = "PerForge"
# # Alert Groups allow you to specify alert recipients for particular mirrors,
# # for example you can assign different individuals or mailing lists
# # notifications for certain groups of mirrors.
# [[alert-groups]]
# # Send notifications for all mirrors to fuu@example.org
# recipient = "fuu@example.org"
# pattern = ".*"
```

# Mirror Configuration

The mirror configuration is where the link between upstream repositories and downstream mirrors is defined. There are
some basic requirements for this:

* Must be a git repository
* Must have a JSON file called `lorry-controller.conf` in the root of the repository.

The repository is specified in the `confgit-url` and `confgit-branch` settings for the controller, and is cloned or
updated when the **Read Configuration** endpoint is accessed.

### Lorry Controller Configuration

The main `lorry-controller.conf` file consists of a list of objects, containing the following required keys and values:

* `type` - String that should be set to `lorries`.
* `interval` - String in ISO8601 duration format. For example `PT3H` corresponds to a 3-hour duration. Specifies the
  interval for mirroring the various lorry configs in this group.
* `timeout` - String in ISO8601 duration format, see `interval`. If mirroring one of the lorry configs takes longer than
  the timeout, it will be cancelled.
* `prefix` - String specifying the downstream group prefix. This is prefixed to the individual lorry names in this group
  on the downstream repository.
* `globs` - Array of Strings specifying the file globs containing the individual lorry configurations. For example,
  the `folder/*.lorry` example given will look for all `.lorry` files in the `folder` directory (
  relative to the `lorry-controller.conf` file)

An example configuration file would look like this:

```json
[
  {
    "type": "lorries",
    "interval": "PT1M",
    "timeout": "PT1M",
    "prefix": "lorry-mirrors/github",
    "globs": [
      "github.lorry"
    ]
  }
]
```

This would mirror any repositories specified in a `github.lorry` file every minute.

The individual lorry mirror configurations are YAML files. These are in the form:

```yaml
mirror-name:
  type: mirror type
  # further mirror config
```

The mirror type currently can be either `git` or `raw-file`. This determines the extra mirror configuration required.

When the mirror type is `git`, the extra configuration options are:

* `url` **Required** - String of the git URL for the repository.
* `lfs` Optional, Default: `false` - If toggled any LFS content will be mirrored from the upstream.
* `check-certificates` Default: `true` - Boolean if the SSL/TLS certificate for the specific repository should be
  checked. If the worker level `check-certificates` option is set to false, this will not turn the checking of
  certificates back on, it can only disable the checking of certificates for the current mirror.
* `ref-patterns` Optional - List of glob patterns that define which git references to mirror.
* `ignore-patterns` Optional - List of glob patterns to exclude from mirrors. NOTE that these take precedence over ref-patterns.

When the mirror type is `raw-file`, the extra configuration options are:

* `urls` **Required** - List of URL mappings, with the following keys:
  * `url` **Required** - String of the file URL to download.
  * `destination` **Required** - String of the directory to store the downloaded file in.
* `check-certificates` Default: `true` - Boolean if the SSL/TLS certificate for the files should be checked. If the
  worker level `check-certificates` option is set to false, this will not turn the checking of certificates back on, it
  can only disable the checking of certificates for the current mirror.
* `sha256sum` Optional - The expected sha256sum of the raw file

With the above, an example lorry mirror configuration could look like the following:

```yaml
octocat/hello-world:
  type: git
  lfs: false
  url: https://github.com/octocat/Hello-World.git

raw-files:
  type: raw-file
  urls:
    - destination: target-directory
      url: https://my-file-host.tld/directory/more-directory/file.tar
      sha256sum: 3a1a7d59eb62f8710a46d86faea9ab9600f948660aed33acd4846658def0ef83
    - destination: another-target-directory
      url: https://my-file-host.tld/directory/another_file.tar
```

If this was used with the controller configuration above, then the two repositories created in your GitLab group would
be at:

* `lorry-mirrors/github/octocat/hello-world`
* `lorry-mirrors/github/raw-files`
