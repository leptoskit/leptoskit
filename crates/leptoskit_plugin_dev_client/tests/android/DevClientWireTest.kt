package dev.leptoskit.plugins.devclient

import dev.leptoskit.bridge.PluginException
import org.junit.Assert.assertEquals
import org.junit.Test
import java.nio.ByteBuffer

/** The same addresses the Rust parser accepts and refuses, without a camera. */
fun main() {
    assertEquals(
        "http://127.0.0.1:9/_leptoskit/dev/run-token/android/guest",
        DevClientWire.canonical("  http://127.0.0.1:9/_leptoskit/dev/run-token  "),
    )
    assertEquals(
        "http://10.0.2.2:43123/_leptoskit/dev/run-token/android/guest",
        DevClientWire.canonical("http://10.0.2.2:43123/_leptoskit/dev/run-token/android/guest"),
    )
    assertEquals(
        "http://192.168.0.10:80/_leptoskit/dev/run-token/android/guest",
        DevClientWire.canonical("http://192.168.0.10/_leptoskit/dev/run-token"),
    )
    assertEquals(
        "https://dev.local:443/_leptoskit/dev/run-token/ios/guest",
        DevClientWire.canonical("https://dev.local/_leptoskit/dev/run-token/ios/guest"),
    )
    assertEquals(
        "http://[::1]:3000/_leptoskit/dev/run-token/android/guest",
        DevClientWire.canonical("http://[::1]:3000/_leptoskit/dev/run-token/android/guest/"),
    )
    for (host in listOf("http://100.101.102.103:7350", "http://mac.tail1234.ts.net:7350", "https://r-a.example.com:443")) {
        assertEquals(
            "$host/_leptoskit/dev/run-token/ios/guest",
            DevClientWire.canonical("$host/_leptoskit/dev/run-token/ios/guest"),
        )
    }
    for (refused in listOf(
        "",
        "ftp://127.0.0.1:1",
        "http://user:pw@127.0.0.1:1/_leptoskit/dev/run-token",
        "http://127.0.0.1:1/_leptoskit/dev/run-token?x=1",
        "http://8.8.8.8:1/_leptoskit/dev/run-token",
        "http://evil.com:1/_leptoskit/dev/run-token",
        // One on the internet needs a name and a certificate for it.
        "https://8.8.8.8/_leptoskit/dev/run-token",
        "https://example/_leptoskit/dev/run-token",
        "https://a..example.com/_leptoskit/dev/run-token",
        "http://100.63.1.1:1/_leptoskit/dev/run-token",
        "http://.ts.net:1/_leptoskit/dev/run-token",
        "http://127.0.0.1:1/other",
        "http://127.0.0.1:1/_leptoskit/dev/run-token/web/guest",
        // The token gates everything, so an address without one names no
        // development guest.
        "http://127.0.0.1:1/_leptoskit/dev",
        "http://127.0.0.1:1/_leptoskit/dev//android/guest",
        "http://127.0.0.1:0",
    )) {
        try {
            DevClientWire.canonical(refused)
            error("expected $refused to be refused")
        } catch (error: PluginException) {
            assertEquals(PluginException.INVALID_ARGUMENT, error.code)
        }
    }
    val address = "https%3A%2F%2Fr-a.example.com%2F_leptoskit%2Fdev%2Frun-token"
    assertEquals(
        "https://r-a.example.com:443/_leptoskit/dev/run-token/android/guest",
        DevClientWire.linked("leptoskit://open?url=$address"),
    )
    for (refused in listOf(
        "leptoskit://open",
        "leptoskit://open?url=",
        "leptoskit://close?url=$address",
        "leptoskit://open?url=$address&url=$address",
        "leptoskit://open?url=$address%3Fx%3D1",
        "leptoskit://open?url=https%3A%2F%2Fexample.com%2F",
        "leptoskit://open?url=%",
        "https://example.com/open?url=$address",
    )) {
        assertEquals(null, DevClientWire.linked(refused))
    }
    val encoded = DevClientWire.encode("ok")
    assertEquals("ok", DevClientWire.text(ByteBuffer.wrap(encoded)))
    assertEquals(4, DevClientWire.status(true).size)
}

class DevClientWireTest {
    @Test
    fun localAddressesMatchTheRustParser() {
        main()
    }
}
