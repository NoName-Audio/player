package dev.verncat.player

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.media.MediaMetadata
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.os.Build
import android.os.IBinder
import android.os.Handler
import android.os.Looper

class MediaPlaybackService : Service() {

    private lateinit var mediaSession: MediaSession
    private lateinit var nm: NotificationManager

    private var currentTitle = ""
    private var currentArtist = ""
    private var currentIsPlaying = false
    private var local = false
    private var currentPositionMs = 0L
    private var currentDurationMs = 0L
    private var started = false
    private var taskRemoved = false
    private val main = Handler(Looper.getMainLooper())
    private val checkDetachedPlayback = object : Runnable {
        override fun run() {
            if (!taskRemoved || !local || MainActivity.instance?.get() != null) return
            if (canControlLocalPlayback()) main.postDelayed(this, 1000) else stopSelf()
        }
    }

    companion object {
        const val ACTION_UPDATE = "dev.verncat.player.UPDATE"
        const val ACTION_PREV   = "dev.verncat.player.PREV"
        const val ACTION_NEXT   = "dev.verncat.player.NEXT"
        const val ACTION_TOGGLE = "dev.verncat.player.TOGGLE"
        const val ACTION_PLAY   = "dev.verncat.player.PLAY"
        const val ACTION_PAUSE  = "dev.verncat.player.PAUSE"
        const val EXTRA_TITLE      = "title"
        const val EXTRA_ARTIST     = "artist"
        const val EXTRA_IS_PLAYING = "is_playing"
        const val EXTRA_POSITION   = "position"
        const val EXTRA_DURATION   = "duration"
        const val CHANNEL_ID = "player_playback"
        const val EXTRA_LOCAL = "local"
        const val NOTIF_ID   = 1
    }

    override fun onCreate() {
        super.onCreate()
        nm = getSystemService(NOTIFICATION_SERVICE) as NotificationManager
        nm.createNotificationChannel(
            NotificationChannel(CHANNEL_ID, "Playback", NotificationManager.IMPORTANCE_LOW).apply {
                setShowBadge(false)
            }
        )
        mediaSession = MediaSession(this, "PlayerSession").apply {
            setCallback(object : MediaSession.Callback() {
                override fun onPlay()                = requestPlayback(true)
                override fun onPause()               = requestPlayback(false)
                override fun onSkipToNext()          = forward("next")
                override fun onSkipToPrevious()      = forward("prev")
                override fun onSeekTo(pos: Long)     = forward("seek:${pos / 1000}")
            })
            isActive = true
        }
    }

    private external fun setLocalPlaying(playing: Boolean): Int
    private external fun setLocalSessionActive(active: Boolean)
    private external fun canControlLocalPlayback(): Boolean

    private fun requestPlayback(playing: Boolean, remoteAction: String = if (playing) "play" else "pause") {
        if (!local) {
            forward(remoteAction)
            return
        }
        currentIsPlaying = when (setLocalPlaying(playing)) {
            1 -> true
            0 -> false
            else -> return
        }
        updatePlaybackState()
        if (started) nm.notify(NOTIF_ID, buildNotification())
        forward("refresh")
    }

    private fun forward(action: String) {
        MainActivity.instance?.get()?.sendToJs(action)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent == null || (!started && intent.action != ACTION_UPDATE)) {
            // Stale notification actions cannot restore an in-memory Rust session.
            stopSelf(startId)
            return START_NOT_STICKY
        }
        when (intent.action) {
            ACTION_UPDATE -> {
                taskRemoved = false
                currentTitle      = intent.getStringExtra(EXTRA_TITLE)     ?: currentTitle
                currentArtist     = intent.getStringExtra(EXTRA_ARTIST)    ?: currentArtist
                currentIsPlaying  = intent.getBooleanExtra(EXTRA_IS_PLAYING, currentIsPlaying)
                local = intent.getBooleanExtra(EXTRA_LOCAL, false)
                currentPositionMs = intent.getLongExtra(EXTRA_POSITION, currentPositionMs)
                currentDurationMs = intent.getLongExtra(EXTRA_DURATION, currentDurationMs)
            }
            ACTION_PREV  -> forward("prev")
            ACTION_NEXT  -> forward("next")
            ACTION_TOGGLE, ACTION_PLAY, ACTION_PAUSE -> {
                when (intent.action) {
                    ACTION_TOGGLE -> requestPlayback(!currentIsPlaying, "toggle")
                    ACTION_PLAY -> requestPlayback(true)
                    ACTION_PAUSE -> requestPlayback(false)
                }
                if (started) return START_NOT_STICKY
            }
        }
        updateSession()
        val notif = buildNotification()
        if (!started) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                startForeground(NOTIF_ID, notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK)
            } else {
                startForeground(NOTIF_ID, notif)
            }
            started = true
        } else {
            nm.notify(NOTIF_ID, notif)
        }
        setLocalSessionActive(local)
        return START_NOT_STICKY
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        super.onTaskRemoved(rootIntent)
        taskRemoved = true
        if (!local) {
            stopSelf()
            return
        }
        main.removeCallbacks(checkDetachedPlayback)
        main.postDelayed(checkDetachedPlayback, 1000)
    }

    private fun updateSession() {
        mediaSession.setMetadata(
            MediaMetadata.Builder()
                .putString(MediaMetadata.METADATA_KEY_TITLE, currentTitle)
                .putString(MediaMetadata.METADATA_KEY_ARTIST, currentArtist)
                .putLong(MediaMetadata.METADATA_KEY_DURATION, currentDurationMs)
                .build()
        )
        updatePlaybackState()
    }

    private fun updatePlaybackState() {
        val state = if (currentIsPlaying) PlaybackState.STATE_PLAYING else PlaybackState.STATE_PAUSED
        mediaSession.setPlaybackState(
            PlaybackState.Builder()
                .setActions(
                    PlaybackState.ACTION_PLAY or PlaybackState.ACTION_PAUSE or PlaybackState.ACTION_PLAY_PAUSE or
                    PlaybackState.ACTION_SKIP_TO_NEXT or PlaybackState.ACTION_SKIP_TO_PREVIOUS or
                    PlaybackState.ACTION_SEEK_TO
                )
                .setState(state, currentPositionMs, if (currentIsPlaying) 1f else 0f)
                .build()
        )
    }

    private fun svcPendingIntent(action: String, code: Int): PendingIntent =
        PendingIntent.getService(
            this, code,
            Intent(this, MediaPlaybackService::class.java).apply { this.action = action },
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )

    private fun buildNotification(): Notification {
        val launchPI = PendingIntent.getActivity(
            this, 0,
            packageManager.getLaunchIntentForPackage(packageName)?.apply {
                flags = Intent.FLAG_ACTIVITY_SINGLE_TOP
            },
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        val playPauseIcon  = if (currentIsPlaying) android.R.drawable.ic_media_pause
                             else android.R.drawable.ic_media_play
        val playPauseLabel = if (currentIsPlaying) "Pause" else "Play"
        val playPauseAct   = ACTION_TOGGLE

        return Notification.Builder(this, CHANNEL_ID)
            .setSmallIcon(android.R.drawable.ic_media_play)
            .setContentTitle(currentTitle.ifEmpty { "Player" })
            .setContentText(currentArtist)
            .setContentIntent(launchPI)
            .setOngoing(currentIsPlaying)
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .setStyle(
                Notification.MediaStyle()
                    .setMediaSession(mediaSession.sessionToken)
                    .setShowActionsInCompactView(0, 1, 2)
            )
            .addAction(
                Notification.Action.Builder(
                    Icon.createWithResource(this, android.R.drawable.ic_media_previous),
                    "Previous", svcPendingIntent(ACTION_PREV, 1)
                ).build()
            )
            .addAction(
                Notification.Action.Builder(
                    Icon.createWithResource(this, playPauseIcon),
                    playPauseLabel, svcPendingIntent(playPauseAct, 2)
                ).build()
            )
            .addAction(
                Notification.Action.Builder(
                    Icon.createWithResource(this, android.R.drawable.ic_media_next),
                    "Next", svcPendingIntent(ACTION_NEXT, 3)
                ).build()
            )
            .build()
    }

    override fun onDestroy() {
        main.removeCallbacks(checkDetachedPlayback)
        if (started) setLocalSessionActive(false)
        super.onDestroy()
        mediaSession.release()
    }

    override fun onBind(intent: Intent?): IBinder? = null
}
