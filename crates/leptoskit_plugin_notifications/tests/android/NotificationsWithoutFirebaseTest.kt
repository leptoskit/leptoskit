package dev.leptoskit.plugins.notifications

import android.app.NotificationManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * Runs only in the fixture app generated with `[native.android] push` and no
 * Firebase settings (`native_plugin_suite --push-without-firebase`), against
 * the manifest that generation and the build merged. The emulator's image has
 * no Google Play services, so the plugin's real answers are the ones for a
 * phone without them. `WebPushTest` has everything after an address is given
 * out, with a fake.
 */
class NotificationsWithoutFirebaseTest {
    private val context: Context = InstrumentationRegistry.getInstrumentation().targetContext

    @Before
    @After
    fun forget() {
        RemoteRegistration.reset()
        WebPushStore(context).write(WebRegistrations())
    }

    /** Google Play services can wake the app with a push, and nothing else
     * on the phone can: only it holds the permission a sender needs. */
    @Test
    fun theMergedManifestLetsOnlyPlayServicesWakeTheReceiver() {
        val packages = context.packageManager
        val receiver = packages.getReceiverInfo(ComponentName(context, WebPushReceiver::class.java), 0)

        assertTrue("exported", receiver.exported)
        assertTrue("enabled", receiver.isEnabled)
        assertEquals("com.google.android.c2dm.permission.SEND", receiver.permission)

        val woken = packages.queryBroadcastReceivers(Intent(WebPushReceiver.RECEIVE).setPackage(context.packageName), 0)
        assertEquals(listOf(WebPushReceiver::class.java.name), woken.map { it.activityInfo.name })

        val asked = packages.getPackageInfo(context.packageName, PackageManager.GET_PERMISSIONS).requestedPermissions
        assertTrue("${asked?.toList()}", checkNotNull(asked).contains("com.google.android.c2dm.permission.RECEIVE"))
        assertThrows(ClassNotFoundException::class.java) { Class.forName("com.google.firebase.FirebaseApp") }
    }

    /** The app is told that the server's key is missing, not a Firebase
     * project, and with a key that this phone has no Play services. */
    @Test
    fun registeringSaysWhatIsMissing() =
        runBlocking(Dispatchers.Main) {
            val plugin = NotificationsPlugin(context)

            try {
                assertEquals("web-key-needed", failure(plugin.invoke(REMOTE_REGISTER, ByteBuffer.allocate(0))))
                assertEquals("play-services-missing", failure(plugin.invoke(REMOTE_REGISTER, request(WebPushKeys.generate().p256dh))))
            } finally {
                plugin.close()
            }
        }

    /** The channel the manifest names for a push that names none exists
     * from the plugin's start. */
    @Test
    fun theManifestsDefaultChannelExists() =
        runBlocking(Dispatchers.Main) {
            assertEquals(NotificationsPlugin.DEFAULT_PUSH_CHANNEL, NotificationsPlugin.manifestPushChannel(context))

            NotificationsPlugin(context).close()

            val manager = context.getSystemService(NotificationManager::class.java)
            assertNotNull(manager.getNotificationChannel(NotificationsPlugin.DEFAULT_PUSH_CHANNEL))
        }

    /** A `REMOTE_REGISTER` request for `key`, little-endian: the key with its
     * length, then no request to replace an address. */
    private fun request(key: String): ByteBuffer =
        ByteBuffer
            .allocate(8 + key.length)
            .order(ByteOrder.LITTLE_ENDIAN)
            .putInt(key.length)
            .put(key.toByteArray())
            .putInt(0)
            .apply { flip() }

    /** The code of a snapshot reply that says registering failed. */
    private fun failure(reply: ByteArray): String {
        val data = ByteBuffer.wrap(reply).order(ByteOrder.LITTLE_ENDIAN)
        data.getLong()
        assertEquals("a failure", FAILED, data.getInt())

        return ByteArray(data.getInt()).also(data::get).toString(Charsets.UTF_8)
    }

    private companion object {
        const val REMOTE_REGISTER = 8
        const val FAILED = 2
    }
}
