package dev.leptoskit.plugins.devclient

import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import dev.leptoskit.mobile.DevelopmentSession
import java.net.URI

/**
 * Opens the app that a link to this one names, such as the link on a guided
 * review's page: `leptoskit://open?url=…`. Any page can have such a link, and
 * whoever made it decides what runs, so this asks first.
 */
object DevClientLink {
    fun open(
        activity: Activity,
        intent: Intent?,
    ) {
        val link = intent?.takeIf { it.action == Intent.ACTION_VIEW }?.dataString ?: return
        // Coming back from the list of recent apps brings the old link again.
        if (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return
        val guest = DevClientWire.linked(link)
        val question = AlertDialog.Builder(activity)
        if (guest == null) {
            question
                .setTitle("This link opens no app")
                .setMessage("Open the review again and use the link there, or scan the code on your computer.")
                .setPositiveButton(android.R.string.ok, null)
        } else {
            question
                .setTitle("Open the app from ${URI(guest).host}?")
                .setMessage("It runs in place of the app that is open here. Only open it if you trust whoever sent it.")
                .setNegativeButton(android.R.string.cancel, null)
                .setPositiveButton("Open") { _, _ -> DevelopmentSession.follow(activity, guest) }
        }
        question.show()
    }
}
