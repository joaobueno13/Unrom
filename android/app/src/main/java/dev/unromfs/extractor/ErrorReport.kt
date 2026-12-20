package dev.unromfs.extractor

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.os.Build
import android.widget.Toast

/** Everything up to the last part of a path; the folders are the user's business. */
private val FOLDERS = Regex("/(storage|sdcard|data)/((?!/storage/)[^:\\n])*(?!/storage/)/")

/** What a bug report or a comparison needs. Keys never get into error messages, and folders are cut here. */
fun errorReport(message: String, app: String, device: String, android: String): String =
    "${message.replace(FOLDERS, "…/")}\n\nUnromFS $app\n$device\nAndroid $android"

fun Context.copyReport(message: String) {
    val app = packageManager.getPackageInfo(packageName, 0).versionName.orEmpty()
    val report = errorReport(message, app, "${Build.MANUFACTURER} ${Build.MODEL}", Build.VERSION.RELEASE)
    getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText(getString(R.string.app_name), report))
    // Newer versions show a confirmation of their own.
    if (Build.VERSION.SDK_INT < 33) Toast.makeText(this, R.string.copied, Toast.LENGTH_SHORT).show()
}
