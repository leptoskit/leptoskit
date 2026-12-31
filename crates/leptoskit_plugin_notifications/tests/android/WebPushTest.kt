package dev.leptoskit.plugins.notifications

import android.Manifest
import android.app.Notification
import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.os.Build
import android.service.notification.StatusBarNotification
import android.util.Base64
import androidx.test.platform.app.InstrumentationRegistry
import dev.leptoskit.bridge.PluginException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test
import java.io.File
import java.math.BigInteger
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.SecureRandom
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECPoint
import java.security.spec.ECPublicKeySpec
import java.util.UUID
import javax.crypto.Cipher
import javax.crypto.KeyAgreement
import javax.crypto.Mac
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/**
 * Pushes with no Firebase project, with a fake Google Play services: what
 * is asked of it, what each answer becomes, and what a push it wakes the
 * app with shows. `setup/android_push` asks the real one.
 */
class WebPushTest {
    private val context: Context = InstrumentationRegistry.getInstrumentation().targetContext
    private val manager = context.getSystemService(NotificationManager::class.java)
    private val directory = File(context.cacheDir, "web-push-${System.nanoTime()}").apply { mkdirs() }
    private val store = WebPushStore(directory)
    private val google = FakePlayServices()
    private val registrar = WebPushRegistrar(store, google)
    private val serverKey = WebPushKeys.generate().p256dh

    @Before
    fun resetBefore() {
        RemoteRegistration.reset()
        ReceivedNotifications.reset()
        WebPushStore(context).write(WebRegistrations())
    }

    @After
    fun resetAfter() {
        resetBefore()
        directory.deleteRecursively()
        manager.deleteNotificationChannel(NotificationsPlugin.DEFAULT_PUSH_CHANNEL)
    }

    /** The example in RFC 8291, appendix A: other people's numbers, so it
     * can't share a mistake with the code. */
    @Test
    fun theStandardsOwnExampleOpens() {
        val scalar = decode("q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94")
        val keys =
            WebPushKeys(
                // A bare P-256 private key needs PKCS #8's wrapping.
                encode(decode("MEECAQAwEwYHKoZIzj0CAQYIKoZIzj0DAQcEJzAlAgEBBCA") + scalar),
                "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4",
                "BTBZMqHH6r4Tts7J_aSIgg",
            )
        val body =
            decode(
                "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS" +
                    "6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN",
            )

        assertEquals("When I grow up, I want to be a watermelon", keys.decrypt(body)?.toString(Charsets.UTF_8))

        val changed = body.copyOf().also { it[it.size - 1] = (it.last() + 1).toByte() }
        assertNull(keys.decrypt(changed))
        assertNull(WebPushKeys.generate().decrypt(body))
        assertNull(keys.decrypt(body.copyOf(40)))
        assertNull(keys.decrypt(ByteArray(0)))
    }

    /** Only the exact form a browser takes is a server's key: 65 bytes that
     * are a point on the curve. */
    @Test
    fun onlyAPointIsAServersKey() {
        assertTrue(WebPushKeys.isServerKey(serverKey))
        assertFalse(WebPushKeys.isServerKey(serverKey.dropLast(1)))
        assertFalse(WebPushKeys.isServerKey("$serverKey="))
        assertFalse(WebPushKeys.isServerKey(encode(byteArrayOf(4) + ByteArray(64) { 1 })))
        assertFalse(WebPushKeys.isServerKey(""))
    }

    /** Asking again gives the same address, under the same name; a server
     * that says the address is dead, or another server, gets a new one
     * under a name never used before, and the old one is given up. */
    @Test
    fun anAddressIsKeptUntilItMustBeReplaced() {
        google.answers = { PlayServicesAnswer.Token("token-${it.name.takeLast(8)}") }

        registrar.register(serverKey, false)
        val first = checkNotNull(store.read().current)
        assertTrue(first.name, Regex("wp:[0-9a-f-]{36}").matches(first.name))
        assertEquals("https://fcm.googleapis.com/fcm/send/token-${first.name.takeLast(8)}", first.endpoint)
        assertEquals(RemoteRegistration.State.WebPush(checkNotNull(first.subscription())), state())

        registrar.register(serverKey, false)
        assertEquals(first, store.read().current)
        assertEquals(listOf(first.name to false, first.name to false), google.asked)

        google.asked.clear()
        registrar.register(serverKey, true)
        val second = checkNotNull(store.read().current)
        assertNotEquals(first.name, second.name)
        assertNotEquals(first.keys, second.keys)
        assertEquals(listOf(second.name to false, first.name to true), google.asked)
        assertEquals(RemoteRegistration.State.WebPush(checkNotNull(second.subscription())), state())

        val otherServer = WebPushKeys.generate().p256dh
        registrar.register(otherServer, false)
        val third = checkNotNull(store.read().current)
        assertNotEquals(second.name, third.name)
        assertEquals(otherServer, third.serverKey)
        assertEquals(WebRegistrations(third), store.read())
    }

    /** One that Play services won't forget is asked about again after the
     * next answer. */
    @Test
    fun anOldAddressIsGivenUpAgainUntilPlayServicesForgetsIt() {
        google.answers = { PlayServicesAnswer.Token("first") }
        registrar.register(serverKey, false)
        val first = checkNotNull(store.read().current)
        google.forgets = false
        registrar.register(serverKey, true)
        assertEquals(listOf(first.name), store.read().retired.map { it.name })

        google.forgets = true
        registrar.register(serverKey, false)
        assertEquals(emptyList<WebRegistration>(), store.read().retired)
    }

    /** What a phone that can't take these pushes says, as codes an app can
     * act on. The registration in use stays. */
    @Test
    fun aPhoneThatCannotSaysWhy() {
        google.answers = { PlayServicesAnswer.Token("works") }
        registrar.register(serverKey, false)
        val kept = store.read().current

        for ((answer, code) in listOf(
            PlayServicesAnswer.Missing to "play-services-missing",
            PlayServicesAnswer.Refused to "play-services-refused",
            PlayServicesAnswer.Token("../another/path") to "token-shape",
            PlayServicesAnswer.Token("") to "token-shape",
        )) {
            google.answers = { answer }
            registrar.register(serverKey, true)
            assertEquals(RemoteRegistration.State.Failed(code), state())
            assertEquals(kept, store.read().current)
        }
    }

    /** A phone that is slow to answer is asked again under the same name,
     * and an answer that comes after its registration was replaced changes
     * nothing. */
    @Test
    fun lateAnswersLeaveNothingBehind() {
        google.answers = { null }
        registrar.register(serverKey, false)
        registrar.register(serverKey, false)
        assertEquals(1, google.asked.distinct().size)
        assertEquals(RemoteRegistration.State.None, state())

        val (early, late) = google.waiting
        early(PlayServicesAnswer.Token("first"))
        val first = checkNotNull(store.read().current)

        google.answers = { PlayServicesAnswer.Token("second") }
        registrar.register(serverKey, true)
        val second = store.read()
        assertNotEquals(first.name, second.current?.name)

        late(PlayServicesAnswer.Token("first-again"))
        assertEquals(second, store.read())
        assertEquals(RemoteRegistration.State.WebPush(checkNotNull(second.current?.subscription())), state())
    }

    /** What is kept survives the process, and a broken file is no
     * registration. */
    @Test
    fun registrationsAreReadBackAsWritten() {
        val one = WebRegistration.fresh(serverKey)
        val two = WebRegistration.fresh(serverKey).copy(endpoint = "https://push.example/2")
        val written = WebRegistrations(two, one, listOf(two, one))
        store.write(written)
        assertEquals(written, WebPushStore(directory).read())

        for (secret in listOf(two.name, two.keys.privateKey, two.keys.auth, "push.example")) {
            assertFalse("$written ${two.keys} ${two.subscription()}".contains(secret))
        }

        checkNotNull(directory.listFiles()).single().writeText("{\"retired\": [{}]}")
        assertEquals(WebRegistrations(), store.read())
    }

    /** A request with a server's key answers the subscription, encoded as
     * the Rust contract reads it, and `REMOTE_TOKEN` repeats it. */
    @Test
    fun aRequestWithAKeyAnswersASubscription() =
        withPlugin(takesWebPush = true) { plugin ->
            google.answers = { PlayServicesAnswer.Token("abc") }

            val reply = plugin.invoke(REMOTE_REGISTER, request(serverKey, 0))
            val subscription = checkNotNull(store.read().current?.subscription())

            for (answer in listOf(reply, plugin.invoke(REMOTE_TOKEN, ByteBuffer.allocate(0)))) {
                assertEquals(
                    5 to listOf(subscription.endpoint, subscription.p256dh, subscription.auth),
                    snapshot(answer),
                )
            }

            assertEquals(87, subscription.p256dh.length)
            assertEquals(22, subscription.auth.length)
        }

    /** Silence is never an old answer. */
    @Test
    fun aPhoneThatStaysSilentIsUnconfirmed() =
        withPlugin(takesWebPush = true) { plugin ->
            google.answers = { null }

            assertEquals(3 to listOf(""), snapshot(plugin.invoke(REMOTE_REGISTER, request(serverKey, 0))))
        }

    /** An app with neither Firebase nor a key is told that a key is
     * missing only when its manifest can take these pushes. Otherwise it
     * hears what it always has. */
    @Test
    fun aKeyIsAskedForOnlyWhereItHelps() {
        for ((takesWebPush, code) in listOf(true to "web-key-needed", false to "firebase-not-configured")) {
            withPlugin(takesWebPush) { plugin ->
                assertEquals(2 to listOf(code), snapshot(plugin.invoke(REMOTE_REGISTER, ByteBuffer.allocate(0))))
                assertEquals(2 to listOf(code), snapshot(plugin.invoke(REMOTE_TOKEN, ByteBuffer.allocate(0))))
            }
        }

        assertEquals(emptyList<Pair<String, Boolean>>(), google.asked)
        // The fixture's manifest declares no receiver.
        assertFalse(WebPushReceiver.isDeclared(context))
    }

    /** An app whose manifest can't take these pushes asks Firebase, key or
     * no key. */
    @Test
    fun aKeyChangesNothingInAnAppWithFirebase() =
        withPlugin(takesWebPush = false, firebase = { RemoteRegistration.noteToken("fcm-token") }) { plugin ->
            assertEquals(4 to listOf("fcm-token"), snapshot(plugin.invoke(REMOTE_REGISTER, request(serverKey, 0))))
            assertEquals(emptyList<Pair<String, Boolean>>(), google.asked)
        }

    @Test
    fun aBrokenRequestIsRefused() =
        withPlugin(takesWebPush = true) { plugin ->
            val trailing = ByteBuffer.wrap(request(serverKey, 0).array() + 0)

            for (payload in listOf(request(serverKey, 2), request("x".repeat(87), 0), request("", 0), trailing)) {
                try {
                    plugin.invoke(REMOTE_REGISTER, payload)
                    fail("A broken request was taken")
                } catch (error: PluginException) {
                    assertEquals(PluginException.INVALID_ARGUMENT, error.code)
                }
            }

            assertEquals(emptyList<Pair<String, Boolean>>(), google.asked)
        }

    /** The app's code gets the flat map Firebase would have given it: the
     * send's own data, with the envelope's three keys winning a clash. */
    @Test
    fun aMessageBecomesTheMapFirebaseGives() {
        val message =
            parse(
                """{"title": "Paid", "body": "Invoice 42", "lkn": "n1", "lklink": "/invoice/42", "lkbadge": 3,
                "silent": true, "image": "https://img.example/a.png", "lktag": "invoices",
                "lk": {"invoice": 42, "lkn": "forged", "nested": {"a": 1}},
                "lka": {"channel": "leptoskit.notifications.money", "color": "#112233", "icon": "coin", "sticky": true}}""",
            )

        assertEquals(
            mapOf("invoice" to "42", "nested" to "{\"a\":1}", "lkn" to "n1", "lklink" to "/invoice/42", "lkbadge" to "3"),
            message?.data,
        )
        assertEquals("Paid" to "Invoice 42", message?.title to message?.body)
        assertEquals(
            PushLook("leptoskit.notifications.money", "#112233", "coin", "invoices", true, 3),
            message?.look,
        )

        val silent = parse("""{"lkdata": true, "lkn": "n2", "title": "no", "lk": {"sync": "orders"}}""")
        assertNull(silent?.title)
        assertNull(silent?.body)
        assertEquals(mapOf("sync" to "orders", "lkn" to "n2"), silent?.data)

        assertNull(parse("""{"title": "Not ours"}"""))
        assertNull(parse("not JSON"))
        assertEquals(PushLook(), parse("""{"lkn": "n3", "lka": 7}""")?.look)
        assertNull(PushLook(color = "red").accent())
    }

    /** A push for the registration in use is shown by the receiver alone,
     * as the send asked, and a tap carries the message's data to the app. */
    @Test
    fun aPushIsShownByTheReceiver() =
        runBlocking {
            allowNotifications()
            val inUse = use()
            val id = notificationId()

            receive(
                inUse,
                """{"title": "Paid", "body": "Invoice 42", "lkn": "$id", "lklink": "/invoice/42",
                "lka": {"channel": "leptoskit.notifications.never-made", "color": "#112233"}}""",
            )

            val posted = awaitNotification(ReceivedNotifications.PUSH_TAG_PREFIX + id)
            assertEquals("Paid", posted.notification.extras.getString(Notification.EXTRA_TITLE))
            assertEquals("Invoice 42", posted.notification.extras.getString(Notification.EXTRA_TEXT))
            assertEquals(Color.rgb(0x11, 0x22, 0x33), posted.notification.color)
            // It names a channel the phone doesn't have.
            assertEquals(NotificationsPlugin.DEFAULT_PUSH_CHANNEL, posted.notification.channelId)
            assertTrue("a tap opens the app", posted.notification.contentIntent.isActivity)
            manager.cancel(posted.tag, posted.id)
        }

    /** One that arrives with the app closed isn't recorded as arrived while
     * it was open. */
    @Test
    fun onlyAPushToAnOpenAppIsRecordedAsShown() =
        runBlocking {
            allowNotifications()

            for ((open, kinds) in listOf(false to emptyList(), true to listOf(ReceivedNotifications.PRESENTED))) {
                val id = notificationId()
                ReceivedNotifications.noteWebPush(context, checkNotNull(parse("""{"title": "Hi", "body": "", "lkn": "$id"}""")), open)

                val posted = awaitNotification(ReceivedNotifications.PUSH_TAG_PREFIX + id)
                assertEquals(kinds, ReceivedNotifications.take().map { it.kind })
                manager.cancel(posted.tag, posted.id)
            }
        }

    @Test
    fun aSilentPushIsKeptForTheAppAndShowsNothing() {
        val id = notificationId()

        receive(use(), """{"lkdata": true, "lkn": "$id", "lk": {"sync": "orders"}}""")

        val item = ReceivedNotifications.take().single()
        assertEquals(ReceivedNotifications.MESSAGE, item.kind)
        assertEquals("orders", JSONObject(item.payload).getString("sync"))
        assertFalse(manager.activeNotifications.any { it.tag == ReceivedNotifications.PUSH_TAG_PREFIX + id })
    }

    /** Anything not encrypted to the registration in use is dropped, and so
     * is anything under another name. */
    @Test
    fun otherPeoplesPushesAreDropped() {
        val push = """{"lkdata": true, "lkn": "n1"}"""
        receive(WebRegistration.fresh(serverKey), push)

        val inUse = use()
        receive(inUse.copy(name = "wp:another"), push)
        receive(inUse.copy(keys = WebPushKeys.generate()), push)
        receive(inUse, "not JSON")
        receive(inUse, push, action = "com.google.android.c2dm.intent.REGISTRATION")
        assertEquals(0, ReceivedNotifications.take().size)

        receive(inUse, push)
        assertEquals(1, ReceivedNotifications.take().size)
    }

    /** Answers as told, and remembers every name it was asked about and
     * whether it was to forget it. */
    private class FakePlayServices : PlayServices {
        val asked = mutableListOf<Pair<String, Boolean>>()
        val waiting = mutableListOf<(PlayServicesAnswer) -> Unit>()
        var answers: (WebRegistration) -> PlayServicesAnswer? = { null }
        var forgets = true

        override fun ask(
            registration: WebRegistration,
            delete: Boolean,
            answer: (PlayServicesAnswer) -> Unit,
        ) {
            asked += registration.name to delete

            if (delete) {
                answer(if (forgets) PlayServicesAnswer.Token("ok") else PlayServicesAnswer.Refused)
            } else {
                answers(registration)?.let(answer) ?: waiting.add(answer)
            }
        }
    }

    private fun state() = RemoteRegistration.current().state

    private fun parse(envelope: String) = WebPushMessage.parse(envelope.toByteArray())

    /** Runs `check` on the main thread, where the plugin lives. */
    private fun withPlugin(
        takesWebPush: Boolean,
        firebase: FirebaseRegistrar =
            FirebaseRegistrar { RemoteRegistration.noteFailure(RemoteRegistration.FailureCode.FIREBASE_NOT_CONFIGURED) },
        check: suspend (NotificationsPlugin) -> Unit,
    ) = runBlocking(Dispatchers.Main) {
        RemoteRegistration.reset()
        val plugin =
            NotificationsPlugin(
                context,
                null,
                firebase,
                WAIT_MILLIS,
                webPush = registrar,
                takesWebPush = takesWebPush,
            )

        try {
            check(plugin)
        } finally {
            plugin.close()
        }
    }

    /** Makes a registration the one the receiver reads. */
    private fun use(): WebRegistration {
        val registration = WebRegistration.fresh(serverKey).copy(endpoint = "https://push.example/1")
        WebPushStore(context).write(WebRegistrations(registration))

        return registration
    }

    private fun receive(
        to: WebRegistration,
        message: String,
        action: String = WebPushReceiver.RECEIVE,
    ) {
        WebPushReceiver().onReceive(
            context,
            Intent(action).putExtra("subtype", to.name).putExtra("rawData", encrypt(to.keys, message.toByteArray())),
        )
    }

    private fun allowNotifications() {
        if (Build.VERSION.SDK_INT >= 33 &&
            context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            // This permission belongs to the disposable test app and lasts until fixture uninstall.
            InstrumentationRegistry
                .getInstrumentation()
                .uiAutomation
                .grantRuntimePermission(context.packageName, Manifest.permission.POST_NOTIFICATIONS)
        }
    }

    private suspend fun awaitNotification(tag: String): StatusBarNotification =
        withTimeout(ARRIVAL_MILLIS) {
            var found = manager.activeNotifications.firstOrNull { it.tag == tag }

            while (found == null) {
                delay(LOOK_MILLIS)
                found = manager.activeNotifications.firstOrNull { it.tag == tag }
            }

            found
        }

    private fun notificationId(): String = UUID.randomUUID().toString()

    /** A `REMOTE_REGISTER` request, little-endian: the key with its length,
     * then the flag. */
    private fun request(
        key: String,
        replace: Int,
    ): ByteBuffer =
        ByteBuffer
            .allocate(8 + key.length)
            .order(ByteOrder.LITTLE_ENDIAN)
            .putInt(key.length)
            .put(key.toByteArray())
            .putInt(replace)
            .apply { flip() }

    /** A snapshot reply's state and every string after it. */
    private fun snapshot(reply: ByteArray): Pair<Int, List<String>> {
        val data = ByteBuffer.wrap(reply).order(ByteOrder.LITTLE_ENDIAN)
        data.getLong()
        val state = data.getInt()
        val strings = mutableListOf<String>()

        while (data.hasRemaining()) {
            strings += ByteArray(data.getInt()).also(data::get).toString(Charsets.UTF_8)
        }

        return state to strings
    }

    /** A server's half of RFC 8291, written apart from the phone's. */
    private fun encrypt(
        to: WebPushKeys,
        plaintext: ByteArray,
    ): ByteArray {
        val generator = KeyPairGenerator.getInstance("EC")
        generator.initialize(ECGenParameterSpec("secp256r1"))
        val sender = generator.generateKeyPair()
        val curve = (sender.public as ECPublicKey).params
        val phone = decode(to.p256dh)
        val point = ECPoint(BigInteger(1, phone.copyOfRange(1, 33)), BigInteger(1, phone.copyOfRange(33, 65)))
        val agreement = KeyAgreement.getInstance("ECDH")
        agreement.init(sender.private)
        agreement.doPhase(KeyFactory.getInstance("EC").generatePublic(ECPublicKeySpec(point, curve)), true)

        // An X.509 public key ends with the point itself.
        val from =
            sender.public.encoded
                .takeLast(65)
                .toByteArray()
        val salt = ByteArray(16).also(SecureRandom()::nextBytes)
        val shared = hmac(decode(to.auth), agreement.generateSecret())
        val input = hmac(shared, "WebPush: info\u0000".toByteArray() + phone + from + 1)
        val mixed = hmac(salt, input)
        val key = hmac(mixed, "Content-Encoding: aes128gcm\u0000".toByteArray() + 1).copyOf(16)
        val nonce = hmac(mixed, "Content-Encoding: nonce\u0000".toByteArray() + 1).copyOf(12)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, nonce))

        return salt + byteArrayOf(0, 0, 16, 0, 65) + from + cipher.doFinal(plaintext + 2 + ByteArray(7))
    }

    private fun hmac(
        key: ByteArray,
        data: ByteArray,
    ): ByteArray = Mac.getInstance("HmacSHA256").apply { init(SecretKeySpec(key, "HmacSHA256")) }.doFinal(data)

    private fun encode(bytes: ByteArray): String = Base64.encodeToString(bytes, BASE64)

    private fun decode(text: String): ByteArray = Base64.decode(text, BASE64)

    private companion object {
        const val REMOTE_TOKEN = 7
        const val REMOTE_REGISTER = 8

        /** How long the plugin waits for an answer that never comes. */
        const val WAIT_MILLIS = 150L
        const val ARRIVAL_MILLIS = 5_000L
        const val LOOK_MILLIS = 20L
        const val BASE64 = Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP
    }
}
