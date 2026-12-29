//! The socket destination may differ from the server address in the Minecraft handshake.
use std::net::IpAddr;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Endpoint {
    pub host: String,
    pub port: u16,
}

impl Endpoint {
    pub async fn resolve(host: &str, port: u16) -> Self {
        let host = socket_host(host);
        #[cfg(windows)]
        if let Some(name) = query_name(host, port) {
            let query = tokio::task::spawn_blocking(move || query_windows(&name));
            if let Ok(Ok(records)) =
                tokio::time::timeout(std::time::Duration::from_secs(3), query).await
            {
                if let Some(destination) = select(records) {
                    return destination;
                }
            }
        }
        Self { host: host.into(), port }
    }

    pub fn address(&self) -> (&str, u16) {
        (&self.host, self.port)
    }
}

fn socket_host(host: &str) -> &str {
    host.strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .filter(|s| s.parse::<IpAddr>().is_ok())
        .unwrap_or(host)
}

#[cfg(any(windows, test))]
fn query_name(host: &str, port: u16) -> Option<String> {
    let host = host.trim_end_matches('.');
    if port != 25565 || host.is_empty() || host.parse::<IpAddr>().is_ok() || host.contains(':') {
        return None;
    }
    Some(format!("_minecraft._tcp.{host}"))
}

#[cfg(any(windows, test))]
struct Record {
    target: String,
    port: u16,
    priority: u16,
    weight: u16,
}

#[cfg(any(windows, test))]
fn select(mut records: Vec<Record>) -> Option<Endpoint> {
    use rand::seq::SliceRandom;

    records.retain(|r| r.port != 0 && !r.target.trim_end_matches('.').is_empty());
    let priority = records.iter().map(|r| r.priority).min()?;
    records.retain(|r| r.priority == priority);
    let mut rng = rand::thread_rng();
    let record = records
        .choose_weighted(&mut rng, |r| u64::from(r.weight))
        .ok()
        .or_else(|| records.choose(&mut rng))?;
    Some(Endpoint {
        host: record.target.trim_end_matches('.').into(),
        port: record.port,
    })
}

#[cfg(windows)]
fn query_windows(name: &str) -> Vec<Record> {
    use std::ffi::{CStr, CString};
    use std::ptr::null_mut;
    use windows_sys::Win32::NetworkManagement::Dns::{
        DnsFree, DnsFreeRecordList, DnsQuery_UTF8, DNSREC_ANSWER, DNSREC_SECTION,
        DNS_QUERY_NO_MULTICAST, DNS_QUERY_TREAT_AS_FQDN, DNS_TYPE_SRV,
    };

    let Ok(name) = CString::new(name) else { return Vec::new() };
    let mut first = null_mut();
    let mut results = Vec::new();
    // DnsQuery_UTF8 owns the linked list and the NUL-terminated target strings.
    // Copy matching answers before freeing that list exactly once on this thread.
    unsafe {
        let status = DnsQuery_UTF8(
            name.as_ptr().cast(),
            DNS_TYPE_SRV,
            DNS_QUERY_TREAT_AS_FQDN | DNS_QUERY_NO_MULTICAST,
            null_mut(),
            &mut first,
            null_mut(),
        );
        if status == 0 {
            let mut current = first;
            while !current.is_null() {
                let record = &*current;
                current = record.pNext;
                if record.wType != DNS_TYPE_SRV || record.Flags.DW & DNSREC_SECTION != DNSREC_ANSWER {
                    continue;
                }
                let data = record.Data.SRV;
                if data.pNameTarget.is_null() {
                    continue;
                }
                if let Ok(target) = CStr::from_ptr(data.pNameTarget.cast()).to_str() {
                    results.push(Record {
                        target: target.into(),
                        port: data.wPort,
                        priority: data.wPriority,
                        weight: data.wWeight,
                    });
                }
            }
        }
        if !first.is_null() {
            DnsFree(first.cast(), DnsFreeRecordList);
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "requires a live Windows DNS resolver and MCBOT_TEST_SRV_HOST"]
    async fn live_windows_srv_lookup() {
        let name = std::env::var("MCBOT_TEST_SRV_HOST").expect("set MCBOT_TEST_SRV_HOST");
        let target = Endpoint::resolve(&name, 25565).await;
        println!("SRV {name} -> {}:{}", target.host, target.port);
        assert_ne!(target.address(), (name.as_str(), 25565));
    }

    #[test]
    fn default_port_service_lookup_only_for_names() {
        assert_eq!(query_name("mc.example.org.", 25565).as_deref(), Some("_minecraft._tcp.mc.example.org"));
        assert_eq!(query_name("mc.example.org", 25566), None);
        for host in ["127.0.0.1", "::1", "[::1]"] {
            assert_eq!(query_name(socket_host(host), 25565), None);
        }
        assert_eq!(socket_host("[::1]"), "::1");
    }

    #[test]
    fn honor_srv_priority_weight_and_target_port() {
        let record = |name: &str, priority, weight, port| Record {
            target: name.into(), priority, weight, port,
        };
        let target = select(vec![
            record("backup.invalid", 10, 50, 25565),
            record("unused.invalid", 5, 0, 25565),
            record("ali.mc.example.org.", 5, 2, 25567),
        ]).unwrap();
        assert_eq!(target.address(), ("ali.mc.example.org", 25567));
        assert_eq!(select(vec![record("ali.mc.example.org.", 0, 0, 25565)]).unwrap().address(), ("ali.mc.example.org", 25565));
        assert!(select(vec![]).is_none());
        assert!(select(vec![record(".", 0, 0, 0)]).is_none());
    }
}
