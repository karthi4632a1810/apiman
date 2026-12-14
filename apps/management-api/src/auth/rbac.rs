use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformRole {
    User,
    SuperAdmin,
}

impl PlatformRole {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "user" => Some(Self::User),
            "super_admin" => Some(Self::SuperAdmin),
            _ => None,
        }
    }

    pub fn permissions(self) -> &'static [&'static str] {
        match self {
            Self::User => &[],
            Self::SuperAdmin => &[
                "platform:read",
                "platform:organizations:manage",
                "platform:users:manage",
                "platform:sessions:revoke",
                "platform:audit:read",
            ],
        }
    }

    #[cfg(test)]
    pub fn has_permission(self, permission: &str) -> bool {
        self.permissions().contains(&permission)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OrganizationRole {
    Owner,
    Admin,
    Developer,
    Analyst,
    Viewer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrganizationPermission {
    OrganizationRead,
    OrganizationManage,
    MembersRead,
    MembersManage,
    ApplicationsRead,
    ApplicationsManage,
    ApiKeysRead,
    ApiKeysManage,
    ProvidersRead,
    ProvidersManage,
    PoliciesRead,
    PoliciesManage,
    UsageRead,
    AuditRead,
}

impl OrganizationPermission {
    pub fn code(self) -> &'static str {
        match self {
            Self::OrganizationRead => "organization:read",
            Self::OrganizationManage => "organization:manage",
            Self::MembersRead => "members:read",
            Self::MembersManage => "members:manage",
            Self::ApplicationsRead => "applications:read",
            Self::ApplicationsManage => "applications:manage",
            Self::ApiKeysRead => "api_keys:read",
            Self::ApiKeysManage => "api_keys:manage",
            Self::ProvidersRead => "providers:read",
            Self::ProvidersManage => "providers:manage",
            Self::PoliciesRead => "policies:read",
            Self::PoliciesManage => "policies:manage",
            Self::UsageRead => "usage:read",
            Self::AuditRead => "audit:read",
        }
    }
}

impl OrganizationRole {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "owner" => Some(Self::Owner),
            "admin" => Some(Self::Admin),
            "developer" => Some(Self::Developer),
            "analyst" => Some(Self::Analyst),
            "viewer" => Some(Self::Viewer),
            _ => None,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Owner => "Organization Owner",
            Self::Admin => "Organization Admin",
            Self::Developer => "Developer",
            Self::Analyst => "Analyst",
            Self::Viewer => "Read Only",
        }
    }

    pub fn permission_list(self) -> &'static [OrganizationPermission] {
        use OrganizationPermission::*;
        match self {
            Self::Owner => &[
                OrganizationRead,
                OrganizationManage,
                MembersRead,
                MembersManage,
                ApplicationsRead,
                ApplicationsManage,
                ApiKeysRead,
                ApiKeysManage,
                ProvidersRead,
                ProvidersManage,
                PoliciesRead,
                PoliciesManage,
                UsageRead,
                AuditRead,
            ],
            Self::Admin => &[
                OrganizationRead,
                MembersRead,
                MembersManage,
                ApplicationsRead,
                ApplicationsManage,
                ApiKeysRead,
                ApiKeysManage,
                ProvidersRead,
                ProvidersManage,
                PoliciesRead,
                PoliciesManage,
                UsageRead,
                AuditRead,
            ],
            Self::Developer => &[
                OrganizationRead,
                ApplicationsRead,
                ApplicationsManage,
                ApiKeysRead,
                ApiKeysManage,
                ProvidersRead,
                PoliciesRead,
                UsageRead,
            ],
            Self::Analyst => &[
                OrganizationRead,
                ApplicationsRead,
                ProvidersRead,
                PoliciesRead,
                UsageRead,
                AuditRead,
            ],
            Self::Viewer => &[OrganizationRead, ApplicationsRead, ProvidersRead, UsageRead],
        }
    }

    pub fn permissions(self) -> Vec<&'static str> {
        self.permission_list().iter().map(|p| p.code()).collect()
    }

    pub fn has_permission(self, permission: OrganizationPermission) -> bool {
        self.permission_list().contains(&permission)
    }

    pub fn can_manage_target_role(self, target: Self) -> bool {
        match self {
            Self::Owner => true,
            Self::Admin => !matches!(target, Self::Owner),
            Self::Developer | Self::Analyst | Self::Viewer => false,
        }
    }
}

pub fn authorize_organization(
    user_status: &str,
    org_status: Option<&str>,
    membership_status: Option<&str>,
    membership_role: Option<&str>,
    required: OrganizationPermission,
) -> Option<OrganizationRole> {
    if user_status != "active"
        || org_status != Some("active")
        || membership_status != Some("active")
    {
        return None;
    }
    let role = OrganizationRole::parse(membership_role?)?;
    role.has_permission(required).then_some(role)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_and_organization_roles_remain_strictly_separated() {
        assert!(PlatformRole::SuperAdmin.has_permission("platform:organizations:manage"));
        assert!(!PlatformRole::User.has_permission("platform:read"));

        // Platform super_admin still has zero tenant permissions without an active org membership.
        assert!(
            authorize_organization(
                "active",
                Some("active"),
                None,
                None,
                OrganizationPermission::OrganizationRead
            )
            .is_none()
        );
    }

    #[test]
    fn role_permissions_and_status_checks_deny_by_default() {
        assert!(OrganizationRole::Owner.has_permission(OrganizationPermission::OrganizationManage));
        assert!(
            !OrganizationRole::Admin.has_permission(OrganizationPermission::OrganizationManage)
        );
        assert!(OrganizationRole::Admin.has_permission(OrganizationPermission::MembersManage));
        assert!(OrganizationRole::Developer.has_permission(OrganizationPermission::ApiKeysManage));
        assert!(!OrganizationRole::Developer.has_permission(OrganizationPermission::MembersManage));
        assert!(OrganizationRole::Analyst.has_permission(OrganizationPermission::AuditRead));
        assert!(!OrganizationRole::Analyst.has_permission(OrganizationPermission::ApiKeysManage));
        assert!(OrganizationRole::Viewer.has_permission(OrganizationPermission::UsageRead));
        assert!(!OrganizationRole::Viewer.has_permission(OrganizationPermission::AuditRead));
        assert_eq!(OrganizationRole::Viewer.display_name(), "Read Only");

        assert!(OrganizationRole::Owner.can_manage_target_role(OrganizationRole::Owner));
        assert!(OrganizationRole::Admin.can_manage_target_role(OrganizationRole::Developer));
        assert!(!OrganizationRole::Admin.can_manage_target_role(OrganizationRole::Owner));
        assert!(!OrganizationRole::Developer.can_manage_target_role(OrganizationRole::Viewer));

        assert!(
            authorize_organization(
                "disabled",
                Some("active"),
                Some("active"),
                Some("owner"),
                OrganizationPermission::OrganizationRead
            )
            .is_none()
        );
        assert!(
            authorize_organization(
                "active",
                Some("suspended"),
                Some("active"),
                Some("owner"),
                OrganizationPermission::OrganizationRead
            )
            .is_none()
        );
        assert!(
            authorize_organization(
                "active",
                Some("active"),
                Some("disabled"),
                Some("owner"),
                OrganizationPermission::OrganizationRead
            )
            .is_none()
        );
        assert_eq!(
            authorize_organization(
                "active",
                Some("active"),
                Some("active"),
                Some("admin"),
                OrganizationPermission::MembersManage
            ),
            Some(OrganizationRole::Admin)
        );
    }
}
