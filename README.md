# Lorry 2

Lorry 2 is a mirroring service primarily for git repositories, designed to allow for changes to upstream projects
without affecting downstream dependencies. This is managed by tracking an upstream repository and pushing any changes to
a separate repository held elsewhere, with manual intervention required to remove references or modify history.

This project is currently under heavy development, and as such is still not complete. Also note that this version will
not be a drop in replacement for the previous version of [Lorry], and as such will require some form of configuration
changes to upgrade to this version.

## Reimplementation in Rust

Lorry 2 is a full reimplementation of the original [Lorry] tool in Rust.
This implementation removes several features which had little to no uptake by users, such as:

- No cascading configuration files
- No bundling or tarball-ing of mirrors
- Dropping support for anything but `git` and raw file upstreams.

Note: For the rest of this documentation, when referring to Lorry this refers to the version in this repository, and not
the previous implementation.

# Usage

Lorry is split into two applications: the controller and the worker. The controller is responsible for tracking the main
mirror configuration (called `confgit`) and distributing work among the various workers.

To configure Lorry completely, you require several pre-configured items and secrets:

* GitLab Instance - this can be the public GitLab.com, or a self-hosted private instance.
* Mirror Group (or subgroup) in GitLab - this will be where Lorry will store the mirrors.
* GitLab Private Access Token - this should be attached to a user capable of creating subgroups and repositories in the
  Mirror group
* SSH Private Key - this will be used to push the git mirrors, and should be configured for the above user or a user who
  will have write access to the created repositories.
* Some repositories to mirror! How about this one?

## Shared Configuration

The following options are common to all applications:

* `--config` No Default
  * Location of an optional configuration file. The config file can contain any other options available on the
    command line for each of the applications.
  * This option is not available in the config file.
* `--log-level` Default: `info`
  * The logging output level for the application. Available options
    are `debug`, `info`, `warning`, `error`, `critical` or `fatal`
  * Config file: `log-level`

## Controller Configuration

The following options are unique to the controller. These can be provided either on the command line, or in a
configuration file. Note that any options passed on the command line will take precedence over any options in the
configuration file.

* `--statedb` **Required**
  * URI pointing to the backing database. Currently, this only supports a `sqlite` database. The URI should include
    the `sqlite://` protocol identifier in this case. Example value for a database at `/db/sqlite.db` would
    be `sqlite:///db/sqlite.db`. This option is required.
  * Config file: `statedb`
* `--port` Default: `3000`
  * The port for the controller to listen on. This covers both user requests and worker communication.
  * Config file: `port`
* `--confgit-url` **Required**
  * URL for the mirror configuration repository.
  * Config file: `confgit-url`
* `--confgit-branch` **Required**
  * Branch to use for the mirror configuration repository.
  * Config file: `confgit-url`
* `--configuration-directory` Default: `.` (current directory)
  * The local directory to clone the mirror configuration repository in to (as specified by `confgit-url`).
  * Config file: `configuration-directory`
* `--downstream` **Required**
  * The "downstream" location to mirror to. Currently only accepts `gitlab` as the option.
  * Config file: `downstream`

Based on the setting of the `downstream` option, extra options are required. For the `gitlab` option:

* `--hostname` **Required**
  * The host name for the downstream host server. When configuring a worker, this should be the same as
    the `downstream-base-url` for a worker.
  * Config file: `hostname`
* `--visibility` **Required**
  * The visibility setting to use when the controller creates a repository for minions to mirror to.
    Possible values are `public`, `internal` and `private`.
  * Config file: `visibility`
* `--gitlab-private-token` **Required**
  * A Gitlab Personal Access Token (PAT) used for access to the gitLab API. This should be from the same gitlab
    instance as specified in `hostname`. This token requires the ability to create repositories and groups on the
    target gitlab.
  * Config file: `gitlab-private-token`
* `--gitlab-insecure-http` Default: `false`
  * Allow connection to the GitLab API using http rather than https. Useful in self-hosted or containerized setups.
  * Config file: `gitlab-insecure-http`

### Configuration File Example

The following is a basic configuration file with all the options. This is written in TOML format

```toml
# Lorry Controller configuration

# Database storing all state and error logs
statedb = "sqlite://sqlite.db"

# Port for the controller to listen on
# port = 3000

# Enable more logging
# log-level = "info"

# Mirror configuration
confgit-url = "https://gitlab.com/mygroup/lorry2-mirror-config"
confgit-branch = "main"

# Directory to store the mirror configuration
# configuration-directory = "."

# Downstream mirror storage
downstream = "gitlab"

# GitLab specific downstream options
hostname = "gitlab.com"
visibility = "internal"
gitlab-private-token = "GITLAB-PRIVATE-TOKEN"
# Set to true if using over http
# gitlab-insecure-http = false
```

### User Endpoints

The following endpoints are available for users to interact with the controller.

#### Health Check

`GET /1.0/health-check`

Returns `200 OK` if there are no issues, or an error message if something is wrong.

#### Read Configuration

`GET /1.0/read-configuration`

This endpoint will cause the controller to clone or update the mirror configuration repository.

Example output:

```text
"Configuration has been updated!"
```

#### List Jobs

`GET /1.0/list-jobs`

Lists of all the jobs that have been run by workers.

Example output:

```json
[
  {
    "id": 1,
    "path": "lorry-mirrors/github/octocat/hello-world",
    "exit_status": {
      "Finished": {
        "exit_code": 0,
        "disk_usage": 311296
      }
    },
    "host": "worker-0"
  }
]
```

#### List Lorries

`GET /1.0/list-lorries`

Lists all the lorries configured on the controller.

Example Output:

```json
[
  {
    "path": "lorry-mirrors/github/octocat/hello-world",
    "name": "lorry-mirrors/github/octocat/hello-world",
    "spec": {
      "type": "git",
      "url": "https://github.com/octocat/Hello-World.git",
      "check-certificates": true,
      "refspecs": null
    },
    "running_job": null,
    "last_run": 1696523383,
    "interval": "PT60S",
    "lorry_timeout": "PT60S",
    "last_run_results": {
      "Finished": {
        "exit_code": 0,
        "disk_usage": 311296
      }
    },
    "last_run_output": "...",
    "purge_before": 1696512967
  }
]
```

#### Purge

`POST /1.0/purge`

Sets the worker repositories to be purged before mirroring again. This has no effect against the downstream repository.

Example Output:

```text
Repo has been marked for deletion from local systems
```

#### Report Errors

`GET /1.0/errors`

Returns a json array of all errors from workers and the controller.

Example Output:

```json
[
  {
    "error_message": "Some Error Message",
    "endpoint": "",
    "timestamp": 1696513195,
    "for_lorry": "lorry-mirrors/github/octocat/hello-world"
  }
]
```

#### Remove Ghost Jobs

`GET /1.0/remove-ghost-jobs`

Removes active jobs which have been running for longer than expected. Checks if a worker has missed several mirroring
cycles and removes any jobs attached to that worker for others to pick up.

Example Output:

```json
{
  "stopped_ghosts": [],
  "failed_to_stop": [],
  "failed_to_check": []
}
```

## Worker Configuration

The following options are unique to the worker. These can be provided either on the command line or in a configuration
file. Note that any options passed ont he command line will take precedence over the configuration file.

* `--controller-address` Default: `http://0.0.0.0:3000`
  * URL of the controller for this worker. Used for requesting jobs.
  * Config file: `controller-address`
* `--controller-timeout` Default: `10`
  * Timeout for response from controller.
  * Config file: `controller-timeout`
* `--sleep` Default: Random time between 30 and 60 seconds
  * Time to sleep between requests for jobs from the controller.
  * Config file: `sleep`
* `--working-area` Default: `workd`
  * Directory to perform mirroring operations inside.
  * Config file: `working-area`
* `--downstream-base-url` **Required**
  * Base URL of the downstream host. This only needs the base URL such as `git@gitlab.com`, any further groups and paths
    will be appended before pushing.
  * Config file: `downstream-base-url`
* `--repack` Default: `true`
  * Whether to run `git gc` on mirrored repos before pushing to the downstream mirror.
  * Config file: `repack`
* `--keep-multiple-backups` Default: `false`
  * Store a timestamped backup of the repository folder after mirroring
  * Config file: `keep-multiple-backups`
* `--push-option` Optional
  * Additional push option arguments to pass to git during `git push` stage. See [git push documentation] for details on
    what options are available. This option can be specified multiple times on both command line and in config file.
  * Config file: `push-option`
* `--check-certificates` Default: `true`
  * Whether to validate upstream SSL/TLS certificates for mirrors.
  * Config file: `check-certificates`
* `--pull-only` Default: `false`
  * Disable push to downstream repository. Only really useful for debugging purposes.
  * Config file: `pull-only`
* `--verbose` Default: `false`
  * Print mirroring logs to stderr. Mirroring logs are only sent to the controller by default.
  * Config file: `verbose`

### Configuration File Example

The following is a basic configuration file with all available options. This is written in TOML format.

```toml
# Lorry Worker configuration

# Controller address for this worker
# controller-address = "http://0.0.0.0:3000"
# Timeout for response from the controller
# controller-timeout = 10

# Time to wait between requests for work to the controller
# sleep = 30

# Main working directory for mirrors
# working-area = "workd"

# Base URL of target git instance
downstream-base-url = "ssh://git@gitlab.com"

# Run garbage collection on the mirror before pushing downstream
# repack = true

# Keep a timestamped backup of each mirror attempt
# keep-multiple-backups = false

# Extra options to pass to git push
# push-option = "some-option"
# push-option = "another-option"

# Validate upstream SSL/TLS certificates
# check-certificates = true

# Disable pushing to downstream
# pull-only = false

# Print mirror logging to stderr
# verbose = false
```

## Mirror Configuration

*TODO*

# Development

# Dependencies

Requires Rust and Cargo. other dependencies are handled by `cargo`. To handle raw-file mirrors, you should also have Git LFS installed on the machine running `lorry` and on your upstream.

Currently we also depend on `curl`, but have an issue to remove that dependency.

# Usage

### CONFGIT

When the controller is run, the admin should send a GET request to its `/1.0/read-configuration` endpoint. This will fetch the configuration repository and read the configuration inside of it, informing the controller what mirrors it should manage. If this configuration is updated, the endpoint should be accessed again so that the controller can see the update.

The repository specifed by `confgit-url` (and `confgit-branch`) must contain a file called `lorry-controller.conf` at its root. This is a JSON file of the following form:
```
[
  {
    "type": "lorries",
    "interval": "foo",
    "timeout": "bar",
    "prefix": "group/subgroup/subsubgroup",
    "globs": [
      "folder/*.lorry"
    ]
  },
...
]
```

A list of maps, each corresponding to some set of mirrors that will be mirrored. Each set of mirrors will be mirrored into the same group. The fields of the map are as follows:

* `type` - should always be set to "lorries". This is some historical baggage and potentially should be removed.
* `interval` - a string in ISO8601 duration format. i.e "PT3H", meaning 3 hours. The mirrors this block specified will be attempted to be mirrored at the interval specified.
* `timeout` - a string in ISO8601 duration format, see `interval`. If a mirroring operation of a mirror in this repository takes longer than the specified duration, it will be cancelled.
* `prefix` - All the mirrors specified by this block will be mirrored under the path specified. This is appended to the mirror host base URI, so will generally correspond to the subgroup path the mirrors will be stored under
* `globs` - The list of mirror specification files that will be used for the mirroring operations. This can use glob syntax. For example, the `folder/*.lorry` example given will look for all `.lorry` files in the `folder` directory (relative to the `lorry-controller.conf` file)

Each mirror config file specified in `globs` will be mirrored to a subgroup under the paths listed in `prefix`, with a name corresponding to that of the file. A mirror config file is a YAML file listing some set of repositories to mirror. Each mirro specification takes the following form:
```
mirror-name:
    type: 
    ...
```

there can be multiple mirrors in a file, each listed as a seperate block. The name of each block (in the example, `mirror-name`) is the name of the repository that will be created under the group corresponding to the config file file, in which the mirror will be stored. The contents of each block depend on the type of repository being mirroed, which is decided by the `type` field, which has two possible values; `git` and `raw-files`.

In the case of `type: git`, the block has an extra `url` field, who's value is the URL of the remote git repository to be mirrored. Such a block would look like:

```
git-mirror-name:
    type: git
    url: http://my-git-host.tld/group/repo.git
```

In the case of `type: raw-file`, the block has a `urls` field, who's value is a list of blocks. Each block has two fields, `url`; the URL of the raw file to be mirrored, and `destination`; a relative path, which is where the file will be mirrored to relative to the mirror repository root. a raw-file block looks like:

```
raw-file-mirror-name:
    type: raw-file
    urls:
        - destination: first_file
          url: https://my-file-host.tld/directory/more-directory/file.tar
        - destination: another_file/subdir
          url: https://my-file-host.tld/directory/another_file.tar
```

Again, remember that a block in `lorry-controller.conf` can include multiple mirror config files, and a mirror config file can specify multiple mirror blocks.

## DB setup instructions
To compile the distributed lorry system, you may need to rebuild the `sqlx-data.json` file, which contains information about the database necessary for SQLX to typecheck your code against. To do this, you will need to run `cargo sqlx prepare --merged` before compilation. Note that you may need to pass `--workspace`,instead, as SQLX are moving between the two flag names. 

If you're moving from the old python version of lorry-controller, you'll need to first convert the sqlite database backing lorry-controller from being managed by `yoyo` to being managed by` sqlx`. This is done by executing the `patch_column_types.sql` and `convert_from_yoyo.sql` queries on the database: 
```
sqlite3 lorries.db '.read patch_column_types.sql'
sqlite3 lorries.db '.read convert_from_yoyo.sql'
```


Contributions that add database migrations or create, modify, or remove queries will be required to regenerate the `sqlx-data.json` file. This can be done by running 
```sqlx database create
sqlx migrate run --source distributed/migrations
```

to create a database with all the migrations, and then running `cargo sqlx prepare --merged`  as above to generate the
JSON. The changes to this file should be tracked in Git.

[Lorry]: https://gitlab.com/CodethinkLabs/lorry/lorry
[git push documentation]: https://git-scm.com/docs/git-push#Documentation/git-push.txt---push-optionltoptiongt