package dev.snapmatch.app

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat

class BotService : Service() {
  private var foregroundSession: Long? = null
  private var wakeLock: PowerManager.WakeLock? = null

  override fun onCreate() {
    super.onCreate()
    service = this
  }

  override fun onBind(intent: Intent?): IBinder? = null

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    val id = intent?.getLongExtra(EXTRA_SESSION, 0) ?: 0
    if (intent?.action == ACTION_STOP) {
      if (foregroundSession == id) nativeStop(id)
      if (requested == null) stopSelfResult(startId)
      return START_NOT_STICKY
    }
    if (requested != id) {
      if (requested == null) stopSelfResult(startId)
      return START_NOT_STICKY
    }
    try {
      showNotification(id)
      foregroundSession = id
      if (wakeLock == null) {
        // Вне режима Doze бот должен получать данные и при погашенном экране.
        wakeLock = getSystemService(PowerManager::class.java)
          .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "SnapMatch:TelegramBot")
          .apply { acquire() }
      }
    } catch (e: RuntimeException) {
      Log.e(TAG, "Could not promote the bot service", e)
      nativeReady(id, false)
      endSession()
      return START_NOT_STICKY
    }
    nativeReady(id, true)
    MainActivity.offerBotNotificationPermission()
    return START_NOT_STICKY
  }

  private fun showNotification(id: Long) {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
      getSystemService(NotificationManager::class.java).createNotificationChannel(
        NotificationChannel(CHANNEL_ID, getString(R.string.bot_notification_channel), NotificationManager.IMPORTANCE_LOW)
      )
    }
    val open = PendingIntent.getActivity(
      this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE
    )
    val stop = PendingIntent.getService(
      this, id.toInt(), Intent(this, BotService::class.java).setAction(ACTION_STOP).putExtra(EXTRA_SESSION, id),
      PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_ONE_SHOT
    )
    val notification = NotificationCompat.Builder(this, CHANNEL_ID)
      .setSmallIcon(R.drawable.ic_bot_notification)
      .setContentTitle(getString(R.string.bot_notification_title))
      .setContentText(getString(R.string.bot_notification_text))
      .setContentIntent(open)
      .setOngoing(true)
      .setOnlyAlertOnce(true)
      .setSilent(true)
      .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
      .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
      .addAction(0, getString(R.string.bot_notification_stop), stop)
      .build()
    val type = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
      ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE else 0
    ServiceCompat.startForeground(this, NOTIFICATION_ID, notification, type)
  }

  private fun releaseWakeLock() {
    wakeLock?.takeIf { it.isHeld }?.release()
    wakeLock = null
  }

  private fun endSession() {
    foregroundSession = null
    stopForeground(STOP_FOREGROUND_REMOVE)
    releaseWakeLock()
    stopSelf()
  }

  override fun onDestroy() {
    foregroundSession?.let { nativeStop(it) }
    releaseWakeLock()
    if (service === this) service = null
    super.onDestroy()
  }

  companion object {
    private const val TAG = "SnapMatchBotService"
    private const val EXTRA_SESSION = "session"
    private const val ACTION_STOP = "dev.snapmatch.app.STOP_BOT"
    private const val CHANNEL_ID = "telegram_bot"
    private const val NOTIFICATION_ID = 101
    private val main = Handler(Looper.getMainLooper())
    // Все обращения к этим полям происходят на главном потоке Android.
    private var service: BotService? = null
    private var requested: Long? = null
    val isHostingBot: Boolean get() = service?.foregroundSession != null

    fun refreshNotification() {
      val running = service ?: return
      running.foregroundSession?.let { running.showNotification(it) }
    }

    @JvmStatic private external fun nativeReady(id: Long, ok: Boolean)
    @JvmStatic private external fun nativeStop(id: Long)

    @JvmStatic fun start(context: Context, id: Long) {
      main.post {
        requested = id
        try {
          ContextCompat.startForegroundService(
            context, Intent(context, BotService::class.java).putExtra(EXTRA_SESSION, id)
          )
        } catch (e: RuntimeException) {
          requested = null
          Log.e(TAG, "Could not start the bot service", e)
          nativeReady(id, false)
        }
      }
    }

    @Suppress("UNUSED_PARAMETER") // Та же JNI-сигнатура, что у start.
    @JvmStatic fun finish(context: Context, id: Long) {
      main.post {
        if (requested == id) {
          requested = null
          service?.endSession()
        }
      }
    }
  }
}
