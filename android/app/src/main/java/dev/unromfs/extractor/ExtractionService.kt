package dev.unromfs.extractor

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.Uri
import android.os.IBinder
import android.os.ParcelFileDescriptor
import android.os.PowerManager
import android.os.SystemClock
import android.provider.OpenableColumns
import android.text.format.Formatter
import androidx.core.app.NotificationCompat
import java.io.IOException
import java.util.concurrent.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

private const val CHANNEL = "extraction"
private const val NOTIFICATION = 1
private const val ACTION_CANCEL = "cancel"

/** Keeps the process and the CPU alive while [Extraction] runs, with progress in a notification. */
class ExtractionService : Service() {
    // Not tied to onDestroy: a run that was told to stop still has to clean up after itself.
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    @Volatile
    private var timedOut = false

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_CANCEL) {
            Extraction.cancel()
            if (Extraction.state.value.active) show(State.Cancelling) else stopSelf()
            return START_NOT_STICKY
        }
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL, getString(R.string.channel_name), NotificationManager.IMPORTANCE_LOW),
        )
        show(State.Checking)
        val request = Extraction.request
        if (request == null) stopSelf() else scope.launch { run(request) }
        return START_NOT_STICKY
    }

    override fun onTimeout(startId: Int, fgsType: Int) {
        timedOut = true
        Extraction.cancel()
        // The system kills the app if the service is still here in a few seconds.
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    private suspend fun run(request: Request) {
        val lock = getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "unromfs:extraction")
        @Suppress("WakelockTimeout") // released below; a large game has no fixed time limit
        lock.acquire()
        val marker = RunMarker(filesDir)
        marker.set(request.out)
        var poll: Job? = null
        val end = try {
            // Polled only from the native call on: before it, the counters are the previous run's.
            extract(request) { poll = scope.launch { pollProgress() } }
        } catch (_: CancellationException) {
            if (timedOut) State.Failed(getString(R.string.timed_out)) else State.Cancelled
        } catch (e: Exception) {
            State.Failed(e.message ?: getString(R.string.internal_error))
        } finally {
            poll?.cancelAndJoin() // or a late update could replace the final notification
            marker.clear()
            lock.release()
        }
        if (!timedOut) {
            show(end)
            stopForeground(STOP_FOREGROUND_DETACH)
            stopSelf()
        }
        // Last: it allows a new start, which the stopSelf above would otherwise kill.
        Extraction.publish(end)
    }

    private fun extract(request: Request, onNativeStart: () -> Unit): State {
        val started = SystemClock.elapsedRealtime()
        val keys = KeyStore(filesDir)
        val prod = keys.prod ?: throw IOException(getString(R.string.missing_prod_keys))
        val title = keys.title
        val uris = listOfNotNull(request.rom, request.update) + request.dlcs
        val names = uris.map(::displayName)
        val files = open(uris, names)
        if (Extraction.cancelRequested) {
            files.forEach(ParcelFileDescriptor::close)
            throw CancellationException()
        }
        onNativeStart()
        val summary = Native.extract(
            files.map(ParcelFileDescriptor::detachFd).toIntArray(),
            names.toTypedArray(),
            request.update != null,
            prod,
            title,
            request.out,
            request.mergeDlc,
        )
        return State.Done(summary, SystemClock.elapsedRealtime() - started)
    }

    private fun open(uris: List<Uri>, names: List<String>): List<ParcelFileDescriptor> {
        val files = mutableListOf<ParcelFileDescriptor>()
        try {
            uris.zip(names).forEach { (uri, name) ->
                val file = try {
                    contentResolver.openFileDescriptor(uri, "r")
                } catch (e: Exception) { // providers throw all sorts of things
                    throw IOException(getString(R.string.cannot_open, name), e)
                } ?: throw IOException(getString(R.string.cannot_open, name))
                files += file
                if (file.statSize < 0) throw IOException(getString(R.string.not_on_device, name))
            }
            return files
        } catch (e: IOException) {
            files.forEach(ParcelFileDescriptor::close)
            throw e
        }
    }

    private suspend fun CoroutineScope.pollProgress() {
        val speed = SpeedMeter()
        while (isActive) {
            delay(500)
            // Repeated because a cancel that lands just before the native call starts is reset by it.
            if (Extraction.cancelRequested) {
                Native.cancel()
                if (isActive && !timedOut) show(State.Cancelling)
                continue
            }
            val (done, total) = Native.progress()
            if (total == 0L || !Extraction.state.value.active) continue
            val state = State.Running(done, total, speed.sample(SystemClock.elapsedRealtime(), done))
            Extraction.publish(state)
            if (isActive && !timedOut) show(state)
        }
    }

    private fun show(state: State) =
        startForeground(NOTIFICATION, notification(state), ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)

    private fun notification(state: State): Notification {
        val open = packageManager.getLaunchIntentForPackage(packageName)?.let {
            PendingIntent.getActivity(this, 0, it, PendingIntent.FLAG_IMMUTABLE)
        }
        val builder = NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_extract)
            .setContentIntent(open)
            .setOnlyAlertOnce(true)
            .setOngoing(state.active)
            .setAutoCancel(!state.active)
        when (state) {
            is State.Running -> {
                builder.setContentTitle(getString(R.string.extracting))
                    .setContentText(progressText(state))
                    .setProgress(100, percent(state), false)
            }
            is State.Done -> builder.setContentTitle(getString(R.string.done))
            State.Cancelled -> builder.setContentTitle(getString(R.string.cancelled))
            is State.Failed -> builder.setContentTitle(getString(R.string.failed)).setContentText(state.message)
            State.Cancelling -> builder.setContentTitle(getString(R.string.cancelling)).setProgress(0, 0, true)
            State.Idle, State.Checking -> builder.setContentTitle(getString(R.string.checking)).setProgress(0, 0, true)
        }
        if (state.active && state != State.Cancelling) {
            val cancel = Intent(this, ExtractionService::class.java).setAction(ACTION_CANCEL)
            builder.addAction(
                0,
                getString(R.string.cancel),
                PendingIntent.getService(this, 0, cancel, PendingIntent.FLAG_IMMUTABLE),
            )
        }
        return builder.build()
    }

    companion object {
        /** False if an extraction is already going. */
        fun start(context: Context, request: Request): Boolean {
            if (!Extraction.begin(request)) return false
            try {
                context.startForegroundService(Intent(context, ExtractionService::class.java))
            } catch (e: IllegalStateException) { // not allowed from the background
                Extraction.publish(State.Failed(context.getString(R.string.internal_error)))
            }
            return true
        }
    }
}

fun percent(state: State.Running): Int =
    if (state.total > 0) (state.done.toDouble() / state.total * 100).toInt() else 0

fun Context.progressText(state: State.Running): String = getString(
    R.string.progress,
    percent(state),
    Formatter.formatShortFileSize(this, state.done),
    Formatter.formatShortFileSize(this, state.total),
    Formatter.formatShortFileSize(this, state.bytesPerSecond),
)

fun Context.displayName(uri: Uri): String {
    val name = try {
        contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
            ?.use { if (it.moveToFirst()) it.getString(0) else null }
    } catch (_: Exception) { // the name is only for messages
        null
    }
    return name ?: uri.lastPathSegment ?: uri.toString()
}
