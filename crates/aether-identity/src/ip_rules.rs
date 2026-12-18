//! Normalize and evaluate IP restrictions for principals.

use serde_json::Value;
use std::collections::BTreeSet;
use std::net::IpAddr;

pub fn normalize_ip_rules(values: Option<Vec<String>>) -> Result<Option<Vec<String>>, String> {
    let Some(values) = values else {
        return Ok(None);
    };
    let mut normalized = Vec::new();
    let mut seen = BTreeSet::new();
    for (index, raw) in values.into_iter().enumerate() {
        let rule = normalize_ip_rule(raw.trim())
            .map_err(|detail| format!("{detail}（第 {} 项）", index + 1))?;
        if seen.insert(rule.clone()) {
            normalized.push(rule);
        }
    }
    Ok((!normalized.is_empty()).then_some(normalized))
}

pub fn parse_json_ip_rules(value: Option<&Value>) -> Result<Option<Value>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    match value {
        Value::Null => Ok(None),
        Value::Array(items) => {
            let mut values = Vec::with_capacity(items.len());
            for item in items {
                let Some(value) = item.as_str() else {
                    return Err("IP 限制规则必须是字符串数组".to_string());
                };
                values.push(value.to_string());
            }
            Ok(normalize_ip_rules(Some(values))?.map(|rules| serde_json::json!(rules)))
        }
        _ => Err("IP 限制规则必须是字符串数组".to_string()),
    }
}

pub fn ip_rules_allow(rules: Option<&[String]>, remote_ip: IpAddr) -> bool {
    let Some(rules) = rules else {
        return true;
    };
    if rules.is_empty() {
        return true;
    }

    let mut has_allow_rule = false;
    let mut matched_allow_rule = false;
    for raw in rules {
        let rule = raw.trim();
        if rule.is_empty() {
            return false;
        }
        let (deny, pattern) = match rule.strip_prefix('!') {
            Some(pattern) => (true, pattern.trim()),
            None => (false, rule),
        };
        if pattern.is_empty() || !valid_ip_rule_pattern(pattern) {
            return false;
        }
        let matched = ip_rule_pattern_matches(pattern, remote_ip);
        if deny && matched {
            return false;
        }
        if !deny {
            has_allow_rule = true;
            if matched {
                matched_allow_rule = true;
            }
        }
    }

    if has_allow_rule {
        matched_allow_rule
    } else {
        true
    }
}

pub fn json_ip_rules_allow(value: Option<&Value>, remote_ip: IpAddr) -> bool {
    let Some(value) = value else {
        return true;
    };
    if value.is_null() {
        return false;
    }
    let Some(items) = value.as_array() else {
        return false;
    };
    if items.is_empty() {
        return false;
    }
    let mut rules = Vec::with_capacity(items.len());
    for item in items {
        let Some(rule) = item.as_str() else {
            return false;
        };
        rules.push(rule.to_string());
    }
    ip_rules_allow(Some(&rules), remote_ip)
}

fn normalize_ip_rule(raw: &str) -> Result<String, String> {
    if raw.is_empty() {
        return Err("IP 限制规则不能为空".to_string());
    }
    let (deny, pattern) = match raw.strip_prefix('!') {
        Some(pattern) => (true, pattern.trim()),
        None => (false, raw),
    };
    if pattern.is_empty() {
        return Err("IP 限制规则不能为空".to_string());
    }
    if !valid_ip_rule_pattern(pattern) {
        return Err(format!("无效的 IP 限制规则: {raw}"));
    }
    if deny {
        Ok(format!("!{pattern}"))
    } else {
        Ok(pattern.to_string())
    }
}

fn valid_ip_rule_pattern(pattern: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if pattern.parse::<IpAddr>().is_ok() {
        return true;
    }
    if valid_cidr_pattern(pattern) {
        return true;
    }
    valid_ipv4_wildcard_pattern(pattern)
}

fn valid_cidr_pattern(pattern: &str) -> bool {
    let Some((host, prefix)) = pattern.split_once('/') else {
        return false;
    };
    let Ok(ip) = host.trim().parse::<IpAddr>() else {
        return false;
    };
    let Ok(prefix) = prefix.trim().parse::<u8>() else {
        return false;
    };
    match ip {
        IpAddr::V4(_) => prefix <= 32,
        IpAddr::V6(_) => prefix <= 128,
    }
}

fn valid_ipv4_wildcard_pattern(pattern: &str) -> bool {
    if !pattern.contains('*') {
        return false;
    }
    let parts = pattern.split('.').collect::<Vec<_>>();
    parts.len() == 4
        && parts
            .iter()
            .all(|part| *part == "*" || part.parse::<u8>().is_ok())
}

pub fn ip_rule_pattern_matches(pattern: &str, remote_ip: IpAddr) -> bool {
    if pattern == "*" {
        return true;
    }
    if let Ok(ip) = pattern.parse::<IpAddr>() {
        return ip == remote_ip;
    }
    if ipv4_wildcard_matches(pattern, remote_ip) {
        return true;
    }
    let Some((network, prefix)) = pattern.split_once('/') else {
        return false;
    };
    let Ok(prefix) = prefix.trim().parse::<u8>() else {
        return false;
    };
    match (network.trim().parse::<IpAddr>(), remote_ip) {
        (Ok(IpAddr::V4(network)), IpAddr::V4(remote)) if prefix <= 32 => {
            let mask = if prefix == 0 {
                0
            } else {
                u32::MAX << (32 - prefix)
            };
            (u32::from(network) & mask) == (u32::from(remote) & mask)
        }
        (Ok(IpAddr::V6(network)), IpAddr::V6(remote)) if prefix <= 128 => {
            let mask = if prefix == 0 {
                0
            } else {
                u128::MAX << (128 - prefix)
            };
            (u128::from(network) & mask) == (u128::from(remote) & mask)
        }
        _ => false,
    }
}

fn ipv4_wildcard_matches(pattern: &str, remote_ip: IpAddr) -> bool {
    let IpAddr::V4(remote_ip) = remote_ip else {
        return false;
    };
    if !valid_ipv4_wildcard_pattern(pattern) {
        return false;
    }
    pattern
        .split('.')
        .zip(remote_ip.octets())
        .all(|(pattern_part, remote_part)| {
            pattern_part == "*" || pattern_part.parse::<u8>() == Ok(remote_part)
        })
}

#[cfg(test)]
mod tests;
