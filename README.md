# Lorry 2 Rust rewrite

This is a re-implementation of the [Lorry](https://gitlab.com/CodethinkLabs/lorry/lorry) tool in Rust. This rewrite differs from the original in that it drops various features that are not used by previous users:

- No cascading configuration files
- No bundling/tarballing of mirrors
- Only supports `git` and raw file upstreams.


It is currently not recommended you use this tool over the previous version as it is still not complete and subject to changes. Furthermore, it is not intended to function as a drop-in replacement.

# Dependencies

Requires Rust and Cargo. other dependencies are handled by `cargo`. To handle raw-file mirrors, you should also have Git LFS installed on the machine running `lorry` and on your upstream


# Usage

See [the old README](https://gitlab.com/CodethinkLabs/lorry/lorry/-/blob/master/README.md) for instructions on passing configuration.