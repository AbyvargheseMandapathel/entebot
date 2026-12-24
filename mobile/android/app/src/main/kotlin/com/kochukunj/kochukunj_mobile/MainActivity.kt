package com.kochukunj.kochukunj_mobile

import android.app.NotificationChannel
import android.app.NotificationManager
import android.os.Build
import android.os.Bundle
import android.view.WindowManager
import io.flutter.embedding.android.FlutterFragmentActivity

class MainActivity : FlutterFragmentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Hide chats in the recent-apps screen and block screenshots.
        window.setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE)
        // The channel the desktop's notifications use (approvals and replies). Creating it again is harmless.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val ch = NotificationChannel("kochukunj_alerts", "Agents", NotificationManager.IMPORTANCE_HIGH)
            ch.description = "Approval requests and replies from your agents"
            getSystemService(NotificationManager::class.java).createNotificationChannel(ch)
        }
    }
}
