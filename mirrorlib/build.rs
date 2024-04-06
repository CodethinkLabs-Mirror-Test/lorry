use tonic_build::configure;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    configure().build_server(false).compile(
        &["proto/gitlab/remote.proto", "proto/gitlab/repository.proto"],
        &["proto/gitlab"],
    )?;
    // compile_protos("proto/service.proto")?;
    Ok(())
}
