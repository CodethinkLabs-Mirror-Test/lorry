


///TODO was suggested we also check enviroment variables
/// In which case what enviroment variable should it *be*?
/// Makes the authoritative decision on whether the operation (whether a fetch, a download,or whatever) should check the SSL certificates of the remote.
/// The decision comes down to which setting is the most specific, specific trumps general.
pub(crate) fn should_check_certificates(
    global_check_certificates: bool,
    per_lorry_check_certificates: bool,
) -> bool {
    global_check_certificates && per_lorry_check_certificates
}