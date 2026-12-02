call_as_app(leptoskit_notifications::Send {
    idempotency_key: "invoice-paid-42".into(),
    spec: leptoskit_notifications::SendSpec {
        category: "billing".into(),
        title: "Invoice paid".into(),
        body: "Invoice #42 is settled.".into(),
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
        local_time: None,
        label: None,
    },
    target: leptoskit_notifications::SendTarget::Recipients(vec![
        "67e55044-10b1-426f-9247-bb680e5fe0c8".parse().expect("a person's id"),
        "0b7f3c2e-9a41-4d0b-8f6e-2c5d8e1a9b30".parse().expect("a person's id"),
    ]),
    validate_only: false,
})
.await?
