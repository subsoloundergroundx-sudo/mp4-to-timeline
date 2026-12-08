package com.subsolo.mp4totimeline

import android.content.Context
import android.net.Uri
import android.provider.MediaStore

/** Um vídeo do aparelho, lido pelo MediaStore. */
data class VideoItem(
    val uri: Uri,
    val name: String,
    val sizeBytes: Long,
    val dateAdded: Long,   // segundos desde 1970 (como o MediaStore)
    val folder: String
)

object MediaLibrary {

    /** Vídeos MP4, do mais recente para o mais antigo. */
    fun loadMp4(context: Context, limit: Int = 500): List<VideoItem> {
        val projection = arrayOf(
            MediaStore.Video.Media._ID,
            MediaStore.Video.Media.DISPLAY_NAME,
            MediaStore.Video.Media.SIZE,
            MediaStore.Video.Media.DATE_ADDED,
            MediaStore.Video.Media.BUCKET_DISPLAY_NAME
        )
        val selection = "${MediaStore.Video.Media.MIME_TYPE} = ?"
        val args = arrayOf("video/mp4")
        val order = "${MediaStore.Video.Media.DATE_ADDED} DESC"

        val result = mutableListOf<VideoItem>()
        context.contentResolver.query(
            MediaStore.Video.Media.EXTERNAL_CONTENT_URI,
            projection,
            selection,
            args,
            order
        )?.use { c ->
            val idCol = c.getColumnIndexOrThrow(MediaStore.Video.Media._ID)
            val nameCol = c.getColumnIndexOrThrow(MediaStore.Video.Media.DISPLAY_NAME)
            val sizeCol = c.getColumnIndexOrThrow(MediaStore.Video.Media.SIZE)
            val dateCol = c.getColumnIndexOrThrow(MediaStore.Video.Media.DATE_ADDED)
            val folderCol = c.getColumnIndexOrThrow(MediaStore.Video.Media.BUCKET_DISPLAY_NAME)
            while (c.moveToNext() && result.size < limit) {
                val id = c.getLong(idCol)
                result += VideoItem(
                    uri = Uri.withAppendedPath(MediaStore.Video.Media.EXTERNAL_CONTENT_URI, id.toString()),
                    name = c.getString(nameCol) ?: "video.mp4",
                    sizeBytes = c.getLong(sizeCol),
                    dateAdded = c.getLong(dateCol),
                    folder = c.getString(folderCol) ?: "Sem pasta"
                )
            }
        }
        return result
    }
}
