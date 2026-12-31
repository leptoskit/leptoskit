package dev.leptoskit.plugins.notifications

import android.app.Activity
import android.app.ActivityManager
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.content.pm.PackageManager
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.Message
import android.os.Messenger
import android.os.RemoteException
import android.util.AtomicFile
import android.util.Base64
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject
import java.io.File
import java.io.FileNotFoundException
import java.io.IOException
import java.math.BigInteger
import java.security.AlgorithmParameters
import java.security.GeneralSecurityException
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.PublicKey
import java.security.SecureRandom
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECParameterSpec
import java.security.spec.ECPoint
import java.security.spec.ECPublicKeySpec
import java.security.spec.PKCS8EncodedKeySpec
import java.util.UUID
import javax.crypto.Cipher
import javax.crypto.KeyAgreement
import javax.crypto.Mac
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/*
 * Pushes with no Firebase project. Google Play services gives out Web Push
 * addresses to any app that names a server's public key, as it does to
 * Chrome. Google documents that for browsers only, so everything here can
 * stop working without notice, and says so with a stable code when it does.
 */

/** A Web Push subscription, as a browser would give it to a server. Its
 * description never prints any of it. */
public data class WebSubscription(
    public val endpoint: String,
    public val p256dh: String,
    public val auth: String,
) {
    override fun toString(): String = "WebSubscription(<redacted>)"
}

/** One registration with Play services: the name it is known by there, the
 * server's key it was made for, and the keys its pushes are encrypted to.
 * `endpoint` is `null` until Play services has answered once. */
internal data class WebRegistration(
    val name: String,
    val serverKey: String,
    val keys: WebPushKeys,
    val endpoint: String? = null,
) {
    override fun toString(): String = "WebRegistration(<redacted>)"

    fun subscription(): WebSubscription? = endpoint?.let { WebSubscription(it, keys.p256dh, keys.auth) }

    companion object {
        /** A registration that has never been asked for. The name is random
         * and never used again: once a name is unregistered, every later
         * address under it is dead, on any phone. */
        fun fresh(serverKey: String) = WebRegistration("wp:${UUID.randomUUID()}", serverKey, WebPushKeys.generate())
    }
}

/** What is kept between launches: the registration in use, the one being
 * made to take its place, and the ones Play services has yet to forget. */
internal data class WebRegistrations(
    val current: WebRegistration? = null,
    val next: WebRegistration? = null,
    val retired: List<WebRegistration> = emptyList(),
)

/**
 * Keeps the registrations in a file that backups and phone-to-phone copies
 * leave out: a copy on a second phone would claim the first one's address.
 */
internal class WebPushStore(
    directory: File,
) {
    constructor(context: Context) : this(context.noBackupFilesDir)

    private val file = AtomicFile(File(directory, FILE))

    /** Reads what was kept. A file that can't be read is no registration,
     * so the next one is made afresh. */
    @Synchronized
    fun read(): WebRegistrations =
        try {
            val saved = JSONObject(file.readFully().toString(Charsets.UTF_8))
            val retired = saved.getJSONArray("retired")

            WebRegistrations(
                saved.optJSONObject("current")?.let(::decode),
                saved.optJSONObject("next")?.let(::decode),
                List(retired.length()) { decode(retired.getJSONObject(it)) },
            )
        } catch (_: FileNotFoundException) {
            WebRegistrations()
        } catch (_: IOException) {
            WebRegistrations()
        } catch (_: JSONException) {
            WebRegistrations()
        }

    @Synchronized
    fun write(registrations: WebRegistrations) {
        val saved =
            JSONObject()
                .put("current", registrations.current?.let(::encode))
                .put("next", registrations.next?.let(::encode))
                .put("retired", JSONArray(registrations.retired.map(::encode)))
        val output = file.startWrite()

        try {
            output.write(saved.toString().toByteArray(Charsets.UTF_8))
            file.finishWrite(output)
        } catch (error: IOException) {
            file.failWrite(output)

            throw error
        }
    }

    private fun encode(registration: WebRegistration): JSONObject =
        JSONObject()
            .put("name", registration.name)
            .put("serverKey", registration.serverKey)
            .put("private", registration.keys.privateKey)
            .put("p256dh", registration.keys.p256dh)
            .put("auth", registration.keys.auth)
            .put("endpoint", registration.endpoint)

    private fun decode(saved: JSONObject) =
        WebRegistration(
            saved.getString("name"),
            saved.getString("serverKey"),
            WebPushKeys(saved.getString("private"), saved.getString("p256dh"), saved.getString("auth")),
            if (saved.has("endpoint")) saved.getString("endpoint") else null,
        )

    private companion object {
        const val FILE = "leptoskit-web-push.json"
    }
}

/** What Play services said to one request. */
internal sealed interface PlayServicesAnswer {
    /** It did as asked. The token is an address's last part. */
    data class Token(
        val value: String,
    ) : PlayServicesAnswer {
        override fun toString(): String = "Token(<redacted>)"
    }

    /** This phone has no Play services to ask. */
    data object Missing : PlayServicesAnswer

    /** It said no, or went away before it answered. */
    data object Refused : PlayServicesAnswer
}

/** The boundary to Google Play services. Tests substitute a fake. */
internal fun interface PlayServices {
    /** Asks for an address under `registration`'s name, or with `delete`
     * gives it up. Answers once, on the main thread, or never. */
    fun ask(
        registration: WebRegistration,
        delete: Boolean,
        answer: (PlayServicesAnswer) -> Unit,
    )
}

/** Asks the installed Play services by a message to the service it binds.
 * The older ways of asking, a broadcast and a started service, go
 * unanswered on current versions. */
internal class SystemPlayServices(
    context: Context,
) : PlayServices {
    private val app = context.applicationContext ?: context

    override fun ask(
        registration: WebRegistration,
        delete: Boolean,
        answer: (PlayServicesAnswer) -> Unit,
    ) {
        PlayServicesRequest(app, registration, delete, answer).start()
    }
}

/** One question and its one answer. It lets go of the service once it is
 * answered, or after [PATIENCE_MILLIS] of silence. */
private class PlayServicesRequest(
    private val app: Context,
    private val registration: WebRegistration,
    private val delete: Boolean,
    private var answer: ((PlayServicesAnswer) -> Unit)?,
) : Handler(Looper.getMainLooper()),
    ServiceConnection {
    fun start() {
        postDelayed({ finish(null) }, PATIENCE_MILLIS)

        try {
            val service = Intent(REGISTER).setPackage(PLAY_SERVICES)

            if (!app.bindService(service, this, Context.BIND_AUTO_CREATE)) finish(PlayServicesAnswer.Missing)
        } catch (_: SecurityException) {
            finish(PlayServicesAnswer.Refused)
        }
    }

    override fun onServiceConnected(
        name: ComponentName,
        binder: IBinder,
    ) {
        val message = Message.obtain(null, REQUEST, 1, 0)
        message.replyTo = Messenger(this)
        message.data =
            Bundle().apply {
                putBoolean("oneWay", false)
                putString("pkg", app.packageName)
                putBundle("data", request())
            }

        try {
            Messenger(binder).send(message)
        } catch (_: RemoteException) {
            finish(PlayServicesAnswer.Refused)
        }
    }

    private fun request() =
        Bundle().apply {
            putString("scope", "GCM")
            putString("sender", registration.serverKey)
            putString("subscription", registration.serverKey)
            putString("X-subscription", registration.serverKey)
            putString("subtype", registration.name)
            putString("X-subtype", registration.name)

            if (delete) putString("delete", "1")
        }

    override fun onServiceDisconnected(name: ComponentName) = finish(PlayServicesAnswer.Refused)

    override fun handleMessage(message: Message) {
        val data = message.data.getBundle("data")
        val token = data?.getString(if (delete) "unregistered" else "registration_id")

        finish(token?.let(PlayServicesAnswer::Token) ?: PlayServicesAnswer.Refused)
    }

    private fun finish(said: PlayServicesAnswer?) {
        val waiting = answer ?: return
        answer = null
        removeCallbacksAndMessages(null)

        try {
            app.unbindService(this)
        } catch (_: IllegalArgumentException) {
            // It was never bound.
        }

        said?.let(waiting)
    }

    private companion object {
        const val PLAY_SERVICES = "com.google.android.gms"
        const val REGISTER = "com.google.android.c2dm.intent.REGISTER"
        const val REQUEST = 1

        /** A phone that has only just started can take this long. The answer
         * still lands in the broker after a caller has stopped waiting. */
        const val PATIENCE_MILLIS = 20_000L
    }
}

/**
 * Registers this app for Web Push and tells [RemoteRegistration] what came
 * of it. Main thread only.
 */
internal class WebPushRegistrar(
    private val store: WebPushStore,
    private val playServices: PlayServices,
) {
    /**
     * Asks for an address made for `serverKey`. The one in use is asked for
     * again under its own name, which gives the same address, unless it was
     * made for another key or `replace` says it is dead. Then a new one is
     * made, and the old one is given up only once the new one exists.
     */
    fun register(
        serverKey: String,
        replace: Boolean,
    ) {
        val saved = store.read()
        val kept = saved.current?.takeIf { it.serverKey == serverKey && !replace }
        // One that was asked for and never answered keeps its name, so a
        // phone that is slow to answer isn't left with a pile of them.
        val asked = kept ?: saved.next?.takeIf { it.serverKey == serverKey } ?: WebRegistration.fresh(serverKey)

        try {
            if (kept == null) store.write(saved.copy(next = asked))
        } catch (_: IOException) {
            // Its pushes could never be read after this process ends.
            return refuse(RemoteRegistration.FailureCode.OS_REFUSED)
        }

        playServices.ask(asked, false) { said ->
            when (said) {
                is PlayServicesAnswer.Token -> accept(asked, said.value)
                PlayServicesAnswer.Missing -> refuse(RemoteRegistration.FailureCode.PLAY_SERVICES_MISSING)
                PlayServicesAnswer.Refused -> refuse(RemoteRegistration.FailureCode.PLAY_SERVICES_REFUSED)
            }
        }
    }

    private fun refuse(code: String) = RemoteRegistration.noteFailure(code)

    private fun accept(
        asked: WebRegistration,
        token: String,
    ) {
        if (!TOKEN.matches(token)) return refuse(RemoteRegistration.FailureCode.TOKEN_SHAPE)

        val saved = store.read()
        val answered = asked.copy(endpoint = ENDPOINT + token)
        val kept =
            when (asked.name) {
                saved.current?.name -> saved.copy(current = answered)

                saved.next?.name -> WebRegistrations(answered, null, saved.retired + listOfNotNull(saved.current))

                // A late answer for one that has been replaced since.
                else -> return
            }

        try {
            store.write(kept)
        } catch (_: IOException) {
            return refuse(RemoteRegistration.FailureCode.OS_REFUSED)
        }

        RemoteRegistration.noteSubscription(checkNotNull(answered.subscription()))
        giveUpRetired()
    }

    /** Tells Play services to forget the registrations that were replaced.
     * One it doesn't answer for is asked about again next time. Its pushes
     * are dropped either way. */
    private fun giveUpRetired() {
        for (old in store.read().retired) {
            playServices.ask(old, true) { said ->
                if (said is PlayServicesAnswer.Token) {
                    forget(old)
                }
            }
        }
    }

    private fun forget(old: WebRegistration) {
        val saved = store.read()

        try {
            store.write(saved.copy(retired = saved.retired.filter { it.name != old.name }))
        } catch (_: IOException) {
            // It is given up a second time, which does no harm.
        }
    }

    private companion object {
        const val ENDPOINT = "https://fcm.googleapis.com/fcm/send/"

        /** URL-safe characters only, so a token can't change the address it
         * ends, and no longer than the contract carries. */
        val TOKEN = Regex("[A-Za-z0-9_:-]{1,2000}")
    }
}

/**
 * What Google Play services wakes with a push, whether or not the app is
 * running. The app's manifest declares it with the permission only Play
 * services holds. It shows the notification itself: no guest is needed.
 */
public class WebPushReceiver : BroadcastReceiver() {
    override fun onReceive(
        context: Context,
        intent: Intent,
    ) {
        if (intent.action != RECEIVE) return
        // Play services sends some pushes as an ordered broadcast and reads
        // this back.
        if (isOrderedBroadcast) resultCode = Activity.RESULT_OK

        val body = intent.getByteArrayExtra("rawData") ?: return
        val current = WebPushStore(context).read().current ?: return

        // Firebase's messages, and those of a registration that has been
        // replaced, are not this one's.
        if (intent.getStringExtra("subtype") != current.name) return

        val message = current.keys.decrypt(body)?.let(WebPushMessage::parse) ?: return
        ReceivedNotifications.noteWebPush(context, message, isAppOpen())
    }

    /** Whether the person is looking at the app. Woken only for this
     * broadcast, the process counts as less than that. */
    private fun isAppOpen(): Boolean {
        val process = ActivityManager.RunningAppProcessInfo()
        ActivityManager.getMyMemoryState(process)

        return process.importance == ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND
    }

    internal companion object {
        const val RECEIVE = "com.google.android.c2dm.intent.RECEIVE"
        private const val SEND_PERMISSION = "com.google.android.c2dm.permission.SEND"

        /** Whether the app's manifest lets pushes in this way, and from Play
         * services alone. */
        fun isDeclared(context: Context): Boolean =
            try {
                context.packageManager
                    .getReceiverInfo(ComponentName(context, WebPushReceiver::class.java), 0)
                    .permission == SEND_PERMISSION
            } catch (_: PackageManager.NameNotFoundException) {
                false
            }
    }
}

/** A decrypted push: what to show, and the flat data map a tap hands the
 * app, in the form Firebase gives it. */
internal data class WebPushMessage(
    val data: Map<String, String>,
    val title: String?,
    val body: String?,
    val look: PushLook,
) {
    companion object {
        /** The envelope's own keys that the app's code reads. They win over
         * a key of the same name in the send's data. */
        private val ENVELOPE = listOf("lkn", "lklink", "lkbadge")

        /** Reads the notifications service's envelope. Everything but the
         * notification's id can be missing from it. `null` when it isn't
         * one. */
        fun parse(plaintext: ByteArray): WebPushMessage? =
            try {
                parse(JSONObject(plaintext.toString(Charsets.UTF_8)))
            } catch (_: JSONException) {
                null
            }

        private fun parse(envelope: JSONObject): WebPushMessage? {
            if (!envelope.has("lkn")) return null
            val android = envelope.optJSONObject("lka")
            val silent = envelope.optBoolean("lkdata")

            return WebPushMessage(
                data = strings(envelope.optJSONObject("lk")) + strings(envelope).filterKeys { it in ENVELOPE },
                title = envelope.text("title").takeUnless { silent },
                body = envelope.text("body").takeUnless { silent },
                look =
                    PushLook(
                        channel = android?.text("channel"),
                        color = android?.text("color"),
                        icon = android?.text("icon"),
                        tag = android?.text("tag") ?: envelope.text("lktag"),
                        sticky = android?.optBoolean("sticky") == true,
                        badge = envelope.optInt("lkbadge", 0),
                    ),
            )
        }

        /** Every value as text, a nested one as its JSON, as FCM carries
         * them. */
        private fun strings(from: JSONObject?): Map<String, String> =
            from
                ?.keys()
                ?.asSequence()
                ?.associateWith { from.get(it).toString() }
                .orEmpty()

        private fun JSONObject.text(name: String): String? = opt(name) as? String
    }
}

/** The receiving half of a subscription's keys, as unpadded URL-safe
 * base64: the private key in PKCS #8, the public point, and the shared
 * secret. */
internal data class WebPushKeys(
    val privateKey: String,
    val p256dh: String,
    val auth: String,
) {
    override fun toString(): String = "WebPushKeys(<redacted>)"

    /** Opens a push body: RFC 8291 over one RFC 8188 `aes128gcm` record.
     * `null` for anything that wasn't encrypted to these keys. */
    fun decrypt(body: ByteArray): ByteArray? =
        try {
            open(body)
        } catch (_: GeneralSecurityException) {
            null
        } catch (_: IllegalArgumentException) {
            null
        }

    private fun open(body: ByteArray): ByteArray? {
        if (body.size <= RECORD_AT || body[SENDER_AT - 1].toInt() != POINT_BYTES) return null
        val salt = body.copyOf(SALT_BYTES)
        val sender = body.copyOfRange(SENDER_AT, RECORD_AT)

        val agreement = KeyAgreement.getInstance("ECDH")
        agreement.init(KeyFactory.getInstance("EC").generatePrivate(PKCS8EncodedKeySpec(decode(privateKey))))
        agreement.doPhase(publicKey(sender), true)
        val info = "WebPush: info\u0000".toByteArray() + decode(p256dh) + sender
        val secret = hkdf(decode(auth), agreement.generateSecret(), info, 32)
        val key = hkdf(salt, secret, "Content-Encoding: aes128gcm\u0000".toByteArray(), 16)
        val nonce = hkdf(salt, secret, "Content-Encoding: nonce\u0000".toByteArray(), 12)

        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(TAG_BITS, nonce))
        val padded = cipher.doFinal(body, RECORD_AT, body.size - RECORD_AT)
        val end = padded.indexOfLast { it.toInt() != 0 }

        // The last record ends with a 2 and then only padding.
        return if (end >= 0 && padded[end].toInt() == 2) padded.copyOf(end) else null
    }

    companion object {
        private const val SALT_BYTES = 16
        private const val COORDINATE_BYTES = 32
        private const val POINT_BYTES = 1 + 2 * COORDINATE_BYTES
        private const val AUTH_BYTES = 16
        private const val TAG_BITS = 128

        /** The sender's point follows the salt, a four-byte record size, and
         * the point's own length. */
        private const val SENDER_AT = SALT_BYTES + 5
        private const val RECORD_AT = SENDER_AT + POINT_BYTES
        private const val BASE64 = Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP

        fun generate(): WebPushKeys {
            val generator = KeyPairGenerator.getInstance("EC")
            generator.initialize(ECGenParameterSpec("secp256r1"))
            val pair = generator.generateKeyPair()
            val auth = ByteArray(AUTH_BYTES).also(SecureRandom()::nextBytes)

            return WebPushKeys(encode(pair.private.encoded), encode(point(pair.public as ECPublicKey)), encode(auth))
        }

        /** Whether `value` is a server's public key: an uncompressed P-256
         * point, in the form a browser takes. */
        fun isServerKey(value: String): Boolean =
            try {
                val point = decode(value)

                encode(point) == value && runCatching { publicKey(point) }.isSuccess
            } catch (_: IllegalArgumentException) {
                false
            }

        private fun encode(bytes: ByteArray): String = Base64.encodeToString(bytes, BASE64)

        private fun decode(text: String): ByteArray = Base64.decode(text, BASE64)

        private fun point(key: ECPublicKey): ByteArray = byteArrayOf(4) + coordinate(key.w.affineX) + coordinate(key.w.affineY)

        private fun coordinate(value: BigInteger): ByteArray {
            val bytes = value.toByteArray().dropWhile { it.toInt() == 0 }.toByteArray()

            return ByteArray(COORDINATE_BYTES - bytes.size) + bytes
        }

        private fun publicKey(point: ByteArray): PublicKey {
            require(point.size == POINT_BYTES && point[0].toInt() == 4)
            val parameters = AlgorithmParameters.getInstance("EC")
            parameters.init(ECGenParameterSpec("secp256r1"))
            val x = BigInteger(1, point.copyOfRange(1, 1 + COORDINATE_BYTES))
            val y = BigInteger(1, point.copyOfRange(1 + COORDINATE_BYTES, POINT_BYTES))
            val curve = parameters.getParameterSpec(ECParameterSpec::class.java)

            return KeyFactory.getInstance("EC").generatePublic(ECPublicKeySpec(ECPoint(x, y), curve))
        }

        /** HKDF-SHA-256 for outputs of at most one block, which is all RFC
         * 8291 needs. */
        private fun hkdf(
            salt: ByteArray,
            secret: ByteArray,
            info: ByteArray,
            length: Int,
        ): ByteArray = hmac(hmac(salt, secret), info + 1).copyOf(length)

        private fun hmac(
            key: ByteArray,
            data: ByteArray,
        ): ByteArray {
            val mac = Mac.getInstance("HmacSHA256")
            mac.init(SecretKeySpec(key, "HmacSHA256"))

            return mac.doFinal(data)
        }
    }
}
