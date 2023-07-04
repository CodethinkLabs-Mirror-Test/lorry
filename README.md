# Lorry 2 Rust rewrite

This is a re-implementation of the [Lorry](https://gitlab.com/CodethinkLabs/lorry/lorry) tool in Rust. This rewrite differs from the original in that it drops various features that are not used by previous users:

- No cascading configuration files
- No bundling/tarballing of mirrors
- Only supports `git` and raw file upstreams.


It is currently not recommended you use this tool over the previous version as it is still not complete and subject to changes. Furthermore, it is not intended to function as a drop-in replacement.

# Dependencies

Requires Rust and Cargo. other dependencies are handled by `cargo`. To handle raw-file mirrors, you should also have Git LFS installed on the machine running `lorry` and on your upstream.




# Usage

See [the old README](https://gitlab.com/CodethinkLabs/lorry/lorry/-/blob/master/README.md) for instructions on passing configuration.


## DB setup instructions
To compile the distributed lorry system, you may need to rebuild the `sqlx-data.json` file, which contains information about the database necessary for SQLX to typecheck your code against. To do this, you will need to run `cargo sqlx prepare --merged` before compilation. Note that you may need to pass `--workspace`,instead, as SQLX are moving between the two flag names. 

If you're moving from the old python version of lorry-controller, you'll need to first convert the sqlite database backing lorry-controller from being managed by `yoyo` to being managed by` sqlx`. This is done by executing the `patch_column_types.sql` and `convert_from_yoyo.sql` queries on the database: 
```
sqlite3 lorries.db '.read patch_column_types.sql'
sqlite3 lorries.db '.read convert_from_yoyo.sql'
```


Contributions that add database migrations or create, modify, or remove queries will be required to regenerate the `sqlx-data.json` file. This can be done by running 
```sqlx database create
sqlx migrate run --source distributed/migrations```, to create a database with all the migrations, and then running `cargo sqlx prepare --merged`  as above to generate the JSON. The changes to this file should be tracked in Git.