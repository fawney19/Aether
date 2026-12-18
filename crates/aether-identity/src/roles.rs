pub const ROLE_USER: &str = "user";
pub const ROLE_ADMIN: &str = "admin";
pub const ROLE_AUDIT_ADMIN: &str = "audit_admin";

pub fn is_full_admin_role(role: &str) -> bool {
    role.trim().eq_ignore_ascii_case(ROLE_ADMIN)
}

pub fn is_audit_admin_role(role: &str) -> bool {
    role.trim().eq_ignore_ascii_case(ROLE_AUDIT_ADMIN)
}

pub fn can_access_admin_console(role: &str) -> bool {
    is_full_admin_role(role) || is_audit_admin_role(role)
}

pub fn can_write_admin_console(role: &str) -> bool {
    is_full_admin_role(role)
}

pub fn normalize_assignable_user_role(role: &str) -> Option<&'static str> {
    match role.trim().to_ascii_lowercase().as_str() {
        ROLE_USER => Some(ROLE_USER),
        ROLE_ADMIN => Some(ROLE_ADMIN),
        ROLE_AUDIT_ADMIN => Some(ROLE_AUDIT_ADMIN),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
