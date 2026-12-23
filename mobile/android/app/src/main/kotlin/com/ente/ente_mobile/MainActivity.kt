package com.ente.ente_mobile

import android.app.NotificationChannel
import android.app.NotificationManager
import android.os.Build
import android.os.Bundle
import io.flutter.embedding.android.FlutterActivity

class MainActivity : FlutterActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // The channel the desktop's notifications use (approvals and replies). Creating it again is harmless.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val ch = NotificationChannel("ente_alerts", "Agents", NotificationManager.IMPORTANCE_HIGH)
            ch.description = "Approval requests and replies from your agents"
            getSystemService(NotificationManager::class.java).createNotificationChannel(ch)
        }
    }
}
