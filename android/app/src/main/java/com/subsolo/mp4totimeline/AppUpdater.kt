package com.subsolo.mp4totimeline

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.core.content.FileProvider
import androidx.core.content.pm.PackageInfoCompat
import java.io.File
import java.net.HttpURLConnection
import java.net.URL

/**
 * Atualizacao do proprio app pelo release "latest" do GitHub, igual ao plugin:
 * consulta o numero do build, baixa o APK e abre o instalador do Android.
 * O usuario confirma com um toque; o Android nao permite instalar em silencio.
 */
object AppUpdater {
    private const val BASE = "https://github.com/subsoloundergroundx-sudo/mp4-to-timeline/releases/download/latest/"

    fun installedBuild(ctx: Context): Long =
        PackageInfoCompat.getLongVersionCode(ctx.packageManager.getPackageInfo(ctx.packageName, 0))

    /** Build publicado no release, ou null se nao deu para consultar. */
    fun remoteBuild(): Long? {
        return try {
            val c = (URL(BASE + "version.txt").openConnection() as HttpURLConnection).apply {
                connectTimeout = 6000
                readTimeout = 6000
            }
            if (c.responseCode != 200) {
                null
            } else {
                c.inputStream.bufferedReader().use { it.readText().trim().toLongOrNull() }
            }
        } catch (e: Exception) {
            null
        }
    }

    /** Baixa o APK do release para o cache do app. Null se falhar. */
    fun download(ctx: Context): File? {
        return try {
            val f = File(ctx.cacheDir, "update.apk")
            val c = (URL(BASE + "MP4ToTimeline.apk").openConnection() as HttpURLConnection).apply {
                connectTimeout = 10000
                readTimeout = 60000
            }
            if (c.responseCode != 200) return null
            c.inputStream.use { i -> f.outputStream().use { o -> i.copyTo(o) } }
            f.takeIf { it.length() > 1_000_000 }
        } catch (e: Exception) {
            null
        }
    }

    /** Novidades da versao publicada (notes.txt do release). Null se nao deu para consultar. */
    fun fetchNotes(): String? {
        return try {
            val c = (URL(BASE + "notes.txt").openConnection() as HttpURLConnection).apply {
                connectTimeout = 6000
                readTimeout = 6000
            }
            if (c.responseCode != 200) null
            else c.inputStream.bufferedReader().use { it.readText().trim().ifEmpty { null } }
        } catch (e: Exception) {
            null
        }
    }

    fun canInstall(ctx: Context): Boolean = ctx.packageManager.canRequestPackageInstalls()

    /** Tela de permissao "instalar apps desconhecidos" deste app. */
    fun unknownSourcesSettings(ctx: Context): Intent =
        Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${ctx.packageName}"))
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)

    /** Abre o instalador do Android com o APK baixado. */
    fun installIntent(ctx: Context, apk: File): Intent {
        val uri = FileProvider.getUriForFile(ctx, "${ctx.packageName}.fileprovider", apk)
        return Intent(Intent.ACTION_VIEW)
            .setDataAndType(uri, "application/vnd.android.package-archive")
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
    }
}
