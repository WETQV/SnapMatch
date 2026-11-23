package dev.snapmatch.app

import android.content.Context
import android.os.Bundle
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  private external fun initCertificateVerifier(context: Context)

  override fun onCreate(savedInstanceState: Bundle?) {
    System.loadLibrary("snapmatch_app")
    initCertificateVerifier(applicationContext)
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
  }
}
