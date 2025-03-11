# Benchmarking

The Lorry repository includes a library and binary called `git-server` which
is used in Lorry's integration tests and can also be used as a standalone
executable for benchmarking.

## Running `git-server`

By default `git-server` will serve any bare repositories found in a directory
called `repos`. You can start the server with it's default settings:

```sh
# With default settings
cargo run --package git-server
# Or with a username/password
cargo run --package git-server -- --auth insecure:insecure
```

### Initialize the test repos directory

```sh
mkdir repos
# Create an empty repository
git init --bare repos/test-a
# Allow push access
git --git-dir=repos/test-a config --local http.receivepack true
# You now have read and write access to the repository 
cd /tmp && git clone http://127.0.0.1:7878/test-a
```

You also use any bare git repository here including Lorry's repository itself.

```sh
cp -r .git repos/lorry2
git --git-dir=repos/lorry2 config --local http.receivepack true
```

### Configure the example Lorry configuration to use the test repository

You can now add as many mirrors as you would like to test locally.

```yaml
lorry-test-a:
    type: git
    url: http://127.0.0.1:7878/test-a
```

A script is also provided to generate a Lorry file with many duplicate mirrors
for testing large workloads.

```sh
scripts/gen_lorry_config.py --url http://127.0.0.1:7878/test-a > example/lorry.yaml
```

Now you can start Lorry and it will run all of the mirror operations defined
in the generated config. Browse to http://127.0.0.1:3000/debug and you should
see all threads active mirroring your repository.

```sh
scripts/watch.sh
```
