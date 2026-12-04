call_as_app(leptoskit_notifications::Send {
    idempotency_key: "spring-sale-2027".into(),
    spec: leptoskit_notifications::SendSpec {
        category: "marketing".into(),
        title: "Spring sale".into(),
        body: "Half price on everything.".into(),
        data: Some(r#"{"sale":"spring"}"#.into()),
        visible_at: None,
        expires_at: None,
        options: leptoskit_notifications::MessageOptions {
            kind: leptoskit_notifications::MessageKind::Notification,
            priority: Some(leptoskit_notifications::SendPriority::High),
            image: Some("https://cdn.notes.example/sale.png".into()),
            sound: Some(leptoskit_notifications::NotificationSound::Named("chime.aiff".into())),
            badge: Some(leptoskit_notifications::BadgeSetting::Set(3)),
            link: Some("/shop".into()),
            collapse_key: Some("spring".into()),
            push_ttl: Some(86_400),
            android: Some(leptoskit_notifications::AndroidOptions {
                channel_id: Some("offers".into()),
                raw_channel_id: None,
                color: Some("#e5304f".into()),
                icon: None,
                tag: Some("sale".into()),
                sticky: Some(false),
            }),
            apple: Some(leptoskit_notifications::AppleOptions {
                subtitle: Some("Today only".into()),
                thread_id: Some("sales".into()),
                category: None,
                interruption_level: Some(leptoskit_notifications::InterruptionLevel::TimeSensitive),
                relevance_score: Some(0.5),
            }),
            web: Some(leptoskit_notifications::WebOptions {
                icon: Some("https://cdn.notes.example/icon.png".into()),
                badge_icon: None,
                actions: vec![
                    leptoskit_notifications::WebPushAction {
                        action: "open".into(),
                        title: "Open".into(),
                    },
                ],
                require_interaction: Some(true),
                dir: Some(leptoskit_notifications::TextDirection::Ltr),
                lang: Some("en".into()),
            }),
        },
        variants: std::collections::BTreeMap::from([
            (
                "fr".into(),
                leptoskit_notifications::Variant {
                    title: Some("Soldes de printemps".into()),
                    body: Some("Moitié prix sur tout.".into()),
                    subtitle: None,
                    actions: std::collections::BTreeMap::from([
                        ("open".into(), "Ouvrir".into()),
                    ]),
                },
            ),
        ]),
        local_time: None,
        label: Some("spring-sale".into()),
    },
    target: leptoskit_notifications::SendTarget::Condition("user.plan == 'pro' && 'news' in topics".into()),
    validate_only: false,
})
.await?
