package dev.snapmatch.app

import android.Manifest
import android.content.Context
import android.os.Build
import android.os.Bundle
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.app.NotificationManagerCompat
import androidx.lifecycle.Lifecycle
import java.lang.ref.WeakReference

class MainActivity : TauriActivity() {
  private external fun initAndroid(context: Context, service: Class<*>)
  private external fun attachWindow()
  private external fun setWindowVisible(visible: Boolean)
  private val notificationPermission = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
    if (granted) BotService.refreshNotification()
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    System.loadLibrary("snapmatch_app")
    initAndroid(applicationContext, BotService::class.java)
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    active = WeakReference(this)
    attachWindow()
    onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
      override fun handleOnBackPressed() {
        moveTaskToBack(true)
      }
    })
  }

  override fun onResume() {
    super.onResume()
    setWindowVisible(true)
    if (BotService.isHostingBot) window.decorView.post { maybeRequestNotifications() }
  }

  override fun onPause() {
    setWindowVisible(false)
    super.onPause()
  }

  private fun maybeRequestNotifications() {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
      !lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED) ||
      NotificationManagerCompat.from(this).areNotificationsEnabled()
    ) return
    val prefs = getSharedPreferences("bot_notifications", MODE_PRIVATE)
    if (prefs.getBoolean("asked", false)) return
    prefs.edit().putBoolean("asked", true).apply()
    notificationPermission.launch(Manifest.permission.POST_NOTIFICATIONS)
  }

  companion object {
    private var active: WeakReference<MainActivity>? = null

    fun offerBotNotificationPermission() {
      active?.get()?.maybeRequestNotifications()
    }
  }
}
