//! Only validated local options can influence TUN. Provider routing is never merged.
use super::EngineError;
use serde_json::{Value, json};
use std::net::IpAddr;

#[derive(Clone)]
pub struct Options {
    pub enabled: bool,
    pub dual: bool,
    pub dns: String,
    pub exclude: String,
    pub processes: String,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            enabled: false,
            dual: false,
            dns: "1.1.1.1".into(),
            exclude: String::new(),
            processes: String::new(),
        }
    }
}
pub struct Plan {
    dual: bool,
    dns: IpAddr,
    exclude: Vec<String>,
    processes: Vec<String>,
}
fn list(input: &str) -> Result<Vec<String>, EngineError> {
    if input.trim().is_empty() {
        return Ok(vec![]);
    }
    let values: Vec<_> = input.split(',').map(|s| s.trim().to_owned()).collect();
    if values.len() > 64 || values.iter().any(|s| s.is_empty() || s.len() > 255) {
        return Err(EngineError::TunOptions);
    }
    Ok(values)
}
impl Options {
    pub fn plan(&self) -> Result<Option<Plan>, EngineError> {
        if !self.enabled {
            return Ok(None);
        }
        let invalid = EngineError::TunOptions;
        let dns: IpAddr = self.dns.trim().parse().map_err(|_| invalid)?;
        if dns.is_loopback()
            || dns.is_multicast()
            || dns.is_unspecified()
            || (!self.dual && dns.is_ipv6())
        {
            return Err(invalid);
        }
        let exclude = list(&self.exclude)?;
        for cidr in &exclude {
            let (addr, bits) = cidr.split_once('/').ok_or(invalid)?;
            let addr: IpAddr = addr.parse().map_err(|_| invalid)?;
            let bits: u32 = bits.parse().map_err(|_| invalid)?;
            let (n, width) = match addr {
                IpAddr::V4(a) => (u32::from(a) as u128, 32),
                IpAddr::V6(a) if self.dual => (u128::from(a), 128),
                _ => return Err(invalid),
            };
            if bits == 0
                || bits > width
                || n.trailing_zeros() < width - bits
                || *cidr != format!("{addr}/{bits}")
            {
                return Err(invalid);
            }
        }
        let mut processes = list(&self.processes)?;
        for process in &mut processes {
            if let Some(stem) = process.strip_suffix(".exe") {
                *process = stem.to_owned()
            }
            if process.is_empty()
                || !process
                    .chars()
                    .all(|c| c.is_alphanumeric() || " ._-".contains(c))
            {
                return Err(invalid);
            }
        }
        Ok(Some(Plan {
            dual: self.dual,
            dns,
            exclude,
            processes,
        }))
    }
}
impl Plan {
    pub fn dual(&self) -> bool {
        self.dual
    }
    pub fn dns(&self) -> IpAddr {
        self.dns
    }
    pub fn routes(&self) -> &'static [&'static str] {
        if self.dual {
            &["0.0.0.0/1", "128.0.0.0/1", "::/1", "8000::/1"]
        } else {
            &["0.0.0.0/1", "128.0.0.0/1"]
        }
    }
    pub(super) fn configure(&self, c: &mut Value) {
        let mut gateway = vec!["172.30.255.1/30"];
        if self.dual {
            gateway.push("fd76:4852::1/126")
        }
        c["inbounds"].as_array_mut().unwrap().push(json!({
            "protocol":"tun","tag":"tun","settings":{
                "name":"HappRS-TUN","gateway":gateway,"dns":[self.dns.to_string()],
                "autoSystemRoutingTable":self.routes(),"autoOutboundsInterface":"auto",
                "autoSystemWfpBlockLeak":["dns"]
            }
        }));
        // Keep the application's UDP interface, but use framed DNS over TCP
        // through VLESS. The DNS rule forwards the original question unchanged.
        let outbounds = c["outbounds"].as_array_mut().unwrap();
        outbounds.push(json!({
            "protocol":"dns", "tag":"tun-dns",
            "settings":{"rewriteNetwork":"tcp","rules":[{"action":"direct"}]},
            "streamSettings":{"sockopt":{"dialerProxy":"proxy"}}
        }));
        let mut rules = vec![
            json!({"inboundTag":["tun"],"network":"udp","port":"53","ip":[self.dns.to_string()],"outboundTag":"tun-dns"}),
            json!({"inboundTag":["tun"],"port":"53,853","outboundTag":"proxy"}),
        ];
        if !self.exclude.is_empty() || !self.processes.is_empty() {
            outbounds.push(json!({"protocol":"freedom","tag":"direct"}));
        }
        for (field, values) in [("ip", &self.exclude), ("process", &self.processes)] {
            if !values.is_empty() {
                rules.push(json!({"inboundTag":["tun"],(field):values,"outboundTag":"direct"}))
            }
        }
        c["routing"] = json!({"rules":rules});
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_invalid_or_overbroad_options() {
        let mut o = Options {
            enabled: true,
            ..Default::default()
        };
        for bad in [
            "0.0.0.0/0",
            "10.1.0.0/8",
            "::/1",
            "127.0.0.1/33",
            "geoip:private",
            "10.0.0.0/8,",
        ] {
            o.exclude = bad.into();
            assert!(o.plan().is_err());
        }
        o.exclude.clear();
        o.processes = "self/".into();
        assert!(o.plan().is_err());
        o.processes.clear();
        o.dns = "::1".into();
        assert!(o.plan().is_err());
        o.enabled = false;
        assert!(o.plan().unwrap().is_none());
    }
    #[test]
    fn only_tun_can_bypass_and_dns_has_priority() {
        let o = Options {
            enabled: true,
            dual: true,
            exclude: "10.0.0.0/8, fd00::/8".into(),
            processes: "app.exe".into(),
            ..Default::default()
        };
        let mut c = json!({"inbounds":[],"outbounds":[]});
        o.plan().unwrap().unwrap().configure(&mut c);
        assert_eq!(
            c["inbounds"][0]["settings"]["autoSystemRoutingTable"][3],
            "8000::/1"
        );
        let rules = c["routing"]["rules"].as_array().unwrap();
        assert_eq!(rules[0]["outboundTag"], "tun-dns");
        assert_eq!(rules[1]["outboundTag"], "proxy");
        assert_eq!(rules[2]["ip"][1], "fd00::/8");
        assert_eq!(rules[3]["process"][0], "app");
        assert!(rules.iter().all(|r| r["inboundTag"] == json!(["tun"])));
    }
    #[test]
    fn udp_dns_uses_the_configured_resolver_via_proxy_without_bypass_rules() {
        let o = Options {
            enabled: true,
            dual: true,
            dns: "2606:4700:4700::1111".into(),
            ..Default::default()
        };
        let mut c = json!({"inbounds":[],"outbounds":[{"tag":"proxy"}]});
        o.plan().unwrap().unwrap().configure(&mut c);
        assert_eq!(c["outbounds"].as_array().unwrap().len(), 2);
        let dns = &c["outbounds"][1];
        assert_eq!(dns["settings"]["rewriteNetwork"], "tcp");
        assert_eq!(dns["streamSettings"]["sockopt"]["dialerProxy"], "proxy");
        let rule = &c["routing"]["rules"][0];
        assert_eq!(rule["network"], "udp");
        assert_eq!(rule["ip"][0], o.dns);
        assert_eq!(rule["port"], "53");
    }
}
