use url::Url;

#[derive(Debug, Default, Clone)]
pub struct UrlBuilder {
    pub username: Option<String>,
    pub private_token: Option<String>,
    pub hostname: Option<String>,
    pub port: Option<u16>,
}

impl UrlBuilder {
    pub fn build(&self, base_url: &Url, insecure: Option<bool>) -> Url {
        let mut mirror_server_base_url = if let Some(ref token) = self.private_token {
            let mut url = base_url.clone();
            if insecure.expect("Internal error: It looks like you want to use a remote downstream but `insecure` hasn't been specified") {
            tracing::info!("Using http to push to mirror");
            url.set_scheme("http").unwrap_or_else(|_| panic!("Internal error: Failed to set scheme for {url}"));
        } else {
            tracing::info!("Using https to push to mirror");
        };
            url.set_username(&self.username.clone().expect("Internal error: private token provided without username - lorry should've caught this earlier!"))
            .expect("Internal error: Lorry failed to apply credentials for downstream server");
            url.set_password(Some(token))
                .expect("Internal error: Lorry failed to apply credentials for downstream server");
            url
        } else if base_url.scheme() == "file" {
            base_url.clone()
        } else {
            tracing::info!("Using ssh to push to mirror");
            Url::parse(&format!(
                "ssh://git@{}",
                base_url.host_str().unwrap_or_else(|| panic!(
                    "Internal error: Lorry passed empty hostname to minion: {}",
                    base_url
                ))
            ))
            .expect("Internal error: Failed to build ssh URL")
        };

        if let Some(host_name) = &self.hostname {
            mirror_server_base_url
                .set_host(Some(host_name))
                .expect("Logic error: Failed to set host name specified in worker conf");
        }

        if let Some(port) = self.port {
            mirror_server_base_url
                .set_port(Some(port))
                .expect("Logic error: Failed to set port number specified in worker conf");
        }

        mirror_server_base_url
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn test_url_builder() {
        let base_url = Url::parse("https://github.com/rsc/hello").unwrap();
        let builder = UrlBuilder {
            username: Some(String::from("oauth2")),
            private_token: Some(String::from("super-secret-token")),
            hostname: Some(String::from("localhost")),
            port: Some(8080),
        };
        let target = builder.build(&base_url, Some(true));
        assert!(target.to_string() == "http://oauth2:super-secret-token@localhost:8080/rsc/hello");
    }


    #[test]
    fn test_url_builder_local() {
        let base_url = Url::parse("file:///tmp/fuubar").unwrap();
        let builder = UrlBuilder::default();
        let target = builder.build(&base_url, Some(true));
        assert!(target.to_string() == "file:///tmp/fuubar");
    }
}
