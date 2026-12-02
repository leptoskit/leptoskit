call_as_app(leptoskit_notifications::Send {
    idempotency_key: "update-to-2.1".into(),
    spec: leptoskit_notifications::SendSpec {
        category: "app".into(),
        title: "Update available".into(),
        body: "Version 2.1 fixes the sign-in bug.".into(),
        data: None,
        visible_at: None,
        expires_at: None,
        options: leptoskit_notifications::MessageOptions {
            kind: leptoskit_notifications::MessageKind::Notification,
            priority: None,
            image: None,
            sound: None,
            badge: None,
            link: None,
            collapse_key: None,
            push_ttl: None,
            android: None,
            apple: None,
            web: None,
        },
        variants: std::collections::BTreeMap::new(),
        local_time: Some(leptoskit_notifications::LocalTime {
            at: "2027-01-14T09:00".into(),
            default_time_zone: Some("Europe/London".into()),
        }),
        label: None,
    },
    target: leptoskit_notifications::SendTarget::Condition("device.platform == 'apns' && device.app_version < '2.1'".into()),
    validate_only: false,
})
.await?
