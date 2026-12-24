//! The way to the internet. Windows brings its own encryption. The appliance has none, so there
//! our program brings one, and Mozilla's list of the offices that may sign certificates.
use ureq::Agent;
use ureq::config::{Config, ConfigBuilder};
use ureq::http::Uri;
use ureq::typestate::AgentScope;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

/// Checks every certificate. The appliance needs a processor with AVX2 (about 2014 or later).
#[cfg(windows)]
pub fn agent(http: ConfigBuilder<AgentScope>) -> Result<Agent, String> {
    Ok(http.tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).build()).build().into())
}

#[cfg(target_os = "linux")]
pub fn agent(http: ConfigBuilder<AgentScope>) -> Result<Agent, String> {
    trusting(http, ureq::tls::RootCerts::WebPki)
}

#[cfg(target_os = "linux")]
fn trusting(http: ConfigBuilder<AgentScope>, offices: ureq::tls::RootCerts) -> Result<Agent, String> {
    // Without these, the encryption would crash.
    macro_rules! has { ($($f:tt)*) => { true $(&& std::arch::is_x86_feature_detected!($f))* } }
    if !has!("aes" "ssse3" "avx" "avx2" "adx" "bmi2" "pclmulqdq") {
        return Err("The processor of this computer is too old for secure connections.".into());
    }
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(std::sync::Arc::new(rustls_graviola::default_provider()))
        .root_certs(offices);
    Ok(http.tls_config(tls.build()).build().into())
}

/// Reads websites for the web view. Without `home`, it never connects to this computer or the
/// home network, also when a name on the internet leads there.
pub fn visitor(http: ConfigBuilder<AgentScope>, home: bool) -> Result<Agent, String> {
    Ok(Agent::with_parts(agent(http)?.config().clone(), DefaultConnector::default(), Outside { home }))
}

#[derive(Debug)]
struct Outside {
    home: bool,
}

impl Resolver for Outside {
    fn resolve(&self, uri: &Uri, config: &Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let all = DefaultResolver::default().resolve(uri, config, timeout)?;
        let mut good = self.empty();
        all.iter().filter(|a| self.home || !policy_engine::is_local_ip(a.ip())).for_each(|a| good.push(*a));
        if good.is_empty() {
            return Err(ureq::Error::Other("this name leads to this computer or your home network".into()));
        }
        Ok(good)
    }
}

#[cfg(test)]
mod home {
    use super::*;

    #[test]
    fn a_name_that_leads_home_is_refused() {
        let http = || Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(5)));
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let visit = |home| visitor(http(), home).unwrap().get(format!("http://localhost:{port}/")).call().unwrap_err().to_string();
        assert!(visit(false).contains("home network"));
        assert!(!visit(true).contains("home network"), "the user said yes");
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::time::Duration;
    use ureq::tls::{Certificate, PemItem, PrivateKey, RootCerts, parse_pem};

    /// Made only for this test, with `tests/certificates.sh`: an office, a good certificate for
    /// "localhost", one for another name, and one that is too old.
    const PEM: &[u8] = include_bytes!("../tests/certificates.pem");

    fn parts() -> (Vec<Certificate<'static>>, PrivateKey<'static>) {
        let (mut certs, mut key) = (vec![], None);
        for item in parse_pem(PEM) {
            match item.unwrap() {
                PemItem::Certificate(c) => certs.push(c),
                PemItem::PrivateKey(k) => key = Some(k),
                _ => {}
            }
        }
        (certs, key.unwrap())
    }

    /// Asks a server on this computer that shows certificate number `n`.
    fn visit(n: usize, trust_the_office: bool) -> Result<String, String> {
        let (certs, key) = parts();
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls_graviola::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certs[n].der().to_vec().into()], rustls::pki_types::PrivatePkcs8KeyDer::from(key.der().to_vec()).into())
            .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = listener.local_addr().unwrap();
        let address = format!("https://localhost:{}/", at.port());
        let server = std::thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            let mut s = rustls::StreamOwned::new(rustls::ServerConnection::new(Arc::new(config)).unwrap(), tcp);
            let mut question = [0; 1000];
            if s.read(&mut question).is_ok_and(|n| n > 0) {
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello");
            }
        });
        let http = Agent::config_builder().timeout_global(Some(Duration::from_secs(20)));
        let offices = if trust_the_office { RootCerts::new_with_certs(&certs[..1]) } else { RootCerts::WebPki };
        let answer = trusting(http, offices).unwrap().get(address).call();
        let _ = TcpStream::connect(at); // the server must not wait for ever when nobody came
        server.join().unwrap();
        answer.and_then(|mut a| a.body_mut().read_to_string()).map_err(|e| e.to_string())
    }

    #[test]
    fn only_a_good_certificate_is_trusted() {
        assert_eq!(visit(1, true).as_deref(), Ok("hello"));
        for (n, trust, why) in [(2, true, "not valid for name"), (3, true, "expired"), (1, false, "UnknownIssuer")] {
            let e = visit(n, trust).unwrap_err();
            assert!(e.contains(why), "{why}: {e}");
        }
    }
}
