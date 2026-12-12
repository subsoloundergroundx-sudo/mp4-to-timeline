package com.subsolo.mp4totimeline

import android.content.ContentUris
import android.content.Context
import android.net.Uri
import android.os.Build
import android.provider.MediaStore
import android.util.Size
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.ui.geometry.Offset
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.align
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items as gridItems
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

// Paleta estilo iOS (tema claro)
private val IosBlue = Color(0xFF007AFF)
private val IosBg = Color(0xFFF2F2F7)
private val IosGray = Color(0xFF8E8E93)
private val IosSegmentBg = Color(0xFFE3E3E8)
private val IosPlaceholder = Color(0xFFE5E5EA)

@Composable
fun IosTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = lightColorScheme(
            primary = IosBlue,
            onPrimary = Color.White,
            background = IosBg,
            onBackground = Color.Black,
            surface = Color.White,
            onSurface = Color.Black
        ),
        content = content
    )
}

@Composable
fun AppScreen(a: ShareActivity) {
    Box(Modifier.fillMaxSize().background(IosBg)) {
        if (a.paired) LibraryScreen(a) else PairScreen(a)
        a.busy?.let { BusyCard(it) }
        // Aviso de atualização (vem do release do GitHub, como no plugin).
        if (a.updateBuild != null) {
            Column(
                Modifier
                    .align(Alignment.TopCenter)
                    .statusBarsPadding()
                    .padding(16.dp)
                    .fillMaxWidth()
            ) {
                IosCard {
                    Text("Nova versão disponível", fontWeight = FontWeight.SemiBold)
                    Spacer(Modifier.height(10.dp))
                    a.updateNotes?.let { notes ->
                        Text(
                            notes,
                            style = MaterialTheme.typography.bodySmall,
                            modifier = Modifier
                                .heightIn(max = 200.dp)
                                .verticalScroll(rememberScrollState())
                        )
                        Spacer(Modifier.height(10.dp))
                    }
                    IosButton(
                        text = if (a.updating) "Baixando..." else "Atualizar",
                        enabled = !a.updating
                    ) { a.startUpdate() }
                }
            }
        }
    }
}

// ---------- Pareamento ----------

@Composable
private fun PairScreen(a: ShareActivity) {
    Column(
        Modifier
            .fillMaxSize()
            .statusBarsPadding()
            .padding(20.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        Text("Parear com o PC", fontSize = 30.sp, fontWeight = FontWeight.Bold)
        Text(
            "Abra o FL Studio com o plugin. O código de 6 dígitos aparece na janela dele.",
            color = IosGray,
            fontSize = 15.sp
        )

        IosCard {
            IosButton(
                text = if (a.searching) "Procurando..." else "Procurar PC",
                enabled = !a.searching
            ) { a.findPc() }
        }

        a.discovered?.let { f ->
            IosCard {
                Text(f.pcName, fontWeight = FontWeight.SemiBold, fontSize = 17.sp)
                Spacer(Modifier.height(8.dp))
                OutlinedTextField(
                    value = a.codeInput,
                    onValueChange = { a.codeInput = it.filter { c -> c.isDigit() }.take(6) },
                    singleLine = true,
                    label = { Text("Código de 6 dígitos") },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    modifier = Modifier.fillMaxWidth()
                )
                Spacer(Modifier.height(12.dp))
                IosButton(text = "Parear") { a.pairDiscovered() }
            }
        }

        a.message?.let { Text(it, color = Color(0xFFD70015), fontSize = 14.sp) }
    }
}

// ---------- Biblioteca ----------

/** Painel de pads (3 x 3): cada toque manda "pressionou" e "soltou" ao plugin. */
@Composable
private fun PadPanel(a: ShareActivity) {
    var cellDp by rememberSaveable { mutableStateOf(56f) }
    val density = LocalDensity.current
    Column(Modifier.fillMaxWidth()) {
        Text("Pads", fontWeight = FontWeight.SemiBold)
        Spacer(Modifier.height(6.dp))
        // IP do PC pelo cabo USB: se preenchido, os toques vão por ele (latência menor).
        var usb by rememberSaveable(a.usbHost) { mutableStateOf(a.usbHost ?: "") }
        OutlinedTextField(
            value = usb,
            onValueChange = {
                usb = it
                a.setUsbHost(it)
            },
            singleLine = true,
            label = { Text("IP USB do PC (vazio = Wi-Fi)") },
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
            modifier = Modifier.fillMaxWidth()
        )
        Spacer(Modifier.height(8.dp))
        for (row in 0 until 3) {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for (col in 0 until 3) {
                    // Pad 1 fica embaixo à esquerda, como no plugin.
                    val idx = (2 - row) * 3 + col
                    PadCell(Modifier.weight(1f), cellDp.dp, a.padPeaks.getOrNull(idx)) { down -> a.padTouch(idx, down) }
                }
            }
            Spacer(Modifier.height(8.dp))
        }
        // Alça: arraste para cima/baixo para deixar os pads maiores ou menores.
        Box(
            Modifier
                .fillMaxWidth()
                .height(24.dp)
                .pointerInput(Unit) {
                    detectDragGestures { change, drag ->
                        change.consume()
                        cellDp = (cellDp + drag.y / density.density).coerceIn(40f, 220f)
                    }
                },
            contentAlignment = Alignment.Center
        ) {
            Text("---", color = IosGray)
        }
    }
}

@Composable
private fun PadCell(modifier: Modifier, height: Dp, peaks: IntArray?, onTouch: (Boolean) -> Unit) {
    var pressed by remember { mutableStateOf(false) }
    val waveColor = if (pressed) Color.White else IosBlue.copy(alpha = 0.55f)
    Box(
        modifier
            .height(height)
            .clip(RoundedCornerShape(10.dp))
            .background(if (pressed) IosBlue else Color.White)
            .pointerInput(Unit) {
                detectTapGestures(
                    onPress = {
                        pressed = true
                        onTouch(true)
                        tryAwaitRelease()
                        pressed = false
                        onTouch(false)
                    }
                )
            }
    ) {
        // Onda do slice (espelhada no centro), uma barra por coluna.
        if (peaks != null && peaks.isNotEmpty()) {
            Canvas(Modifier.fillMaxSize().padding(6.dp)) {
                val n = peaks.size
                val colW = size.width / n
                val mid = size.height / 2f
                for (i in 0 until n) {
                    val h = (peaks[i] / 255f) * (size.height / 2f)
                    val x = i * colW + colW / 2f
                    drawLine(
                        color = waveColor,
                        start = Offset(x, mid - h.coerceAtLeast(0.5f)),
                        end = Offset(x, mid + h.coerceAtLeast(0.5f)),
                        strokeWidth = (colW * 0.7f).coerceAtLeast(1f)
                    )
                }
            }
        }
    }
}

@Composable
private fun LibraryScreen(a: ShareActivity) {
    var tab by rememberSaveable { mutableStateOf(0) }
    var size by rememberSaveable { mutableStateOf(1) }   // 0 = pequeno, 1 = grande (padrão)
    var folder by rememberSaveable { mutableStateOf<String?>(null) }

    Column(
        Modifier
            .fillMaxSize()
            .statusBarsPadding()
            .padding(horizontal = 16.dp, vertical = 12.dp)
    ) {
        Text("Vídeos", fontSize = 30.sp, fontWeight = FontWeight.Bold)
        Text("Pareado com ${a.pcName}", color = IosGray, fontSize = 14.sp)
        Spacer(Modifier.height(12.dp))
        Segmented(listOf("Recentes", "Pastas", "Áudio"), tab) {
            tab = it
            folder = null
        }
        Spacer(Modifier.height(8.dp))
        Segmented(listOf("Pequeno", "Grande"), size) { size = it }
        Spacer(Modifier.height(12.dp))

        PadPanel(a)
        Spacer(Modifier.height(12.dp))

        if (!a.mediaGranted) {
            IosCard {
                Text("Permita o acesso aos vídeos para listar os MP4 do aparelho.")
                Spacer(Modifier.height(10.dp))
                IosButton(text = "Permitir acesso") { a.requestMedia() }
            }
        } else if (tab == 2) {
            if (a.audio.isEmpty()) {
                Text("Nenhum áudio (WAV, MP3, M4A) encontrado.", color = IosGray)
            } else {
                VideoGrid(a.audio.take(300), big = size == 1) { a.sendVideo(it) }
            }
        } else if (a.videos.isEmpty()) {
            Text("Nenhum MP4 encontrado no aparelho.", color = IosGray)
        } else if (tab == 0) {
            VideoGrid(a.videos.take(300), big = size == 1) { a.sendVideo(it) }
        } else {
            val groups = remember(a.videos) {
                a.videos.groupBy { it.folder }.toList()
                    .sortedByDescending { it.second.first().dateAdded }
            }
            val current = folder
            if (current == null) {
                FolderList(groups) { folder = it }
            } else {
                Text(
                    "‹ Pastas",
                    color = IosBlue,
                    fontSize = 17.sp,
                    modifier = Modifier
                        .clickable { folder = null }
                        .padding(vertical = 6.dp)
                )
                VideoGrid(groups.firstOrNull { it.first == current }?.second.orEmpty(), big = size == 1) {
                    a.sendVideo(it)
                }
            }
        }

        a.message?.let {
            Spacer(Modifier.height(8.dp))
            Text(it, color = Color.Black, fontSize = 14.sp)
        }
    }
}

// ---------- Grade de miniaturas ----------

@Composable
private fun ColumnScope.VideoGrid(videos: List<VideoItem>, big: Boolean, onPick: (VideoItem) -> Unit) {
    LazyVerticalGrid(
        columns = GridCells.Fixed(if (big) 2 else 3),
        modifier = Modifier.fillMaxWidth().weight(1f),
        contentPadding = PaddingValues(bottom = 24.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        gridItems(videos, key = { it.uri.toString() }) { v ->
            VideoTile(v, big) { onPick(v) }
        }
    }
}

@Composable
private fun VideoTile(v: VideoItem, big: Boolean, onClick: () -> Unit) {
    Column(Modifier.clickable { onClick() }) {
        Thumb(
            uri = v.uri,
            modifier = Modifier
                .fillMaxWidth()
                .aspectRatio(1f)
                .clip(RoundedCornerShape(12.dp))
                .background(IosPlaceholder)
        )
        Spacer(Modifier.height(6.dp))
        Text(
            v.name,
            fontSize = if (big) 14.sp else 12.sp,
            fontWeight = FontWeight.Medium,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis
        )
        Text(fmtSize(v.sizeBytes), color = IosGray, fontSize = 11.sp)
    }
}

@Composable
private fun Thumb(uri: Uri, modifier: Modifier) {
    val context = LocalContext.current
    val bitmap by produceState<ImageBitmap?>(initialValue = null, uri) {
        value = withContext(Dispatchers.IO) { loadThumb(context, uri) }
    }
    Box(modifier, contentAlignment = Alignment.Center) {
        bitmap?.let {
            Image(
                bitmap = it,
                contentDescription = null,
                contentScale = ContentScale.Crop,
                modifier = Modifier.fillMaxSize()
            )
        }
    }
}

/** Miniatura do vídeo pelo MediaStore (funciona no Android 8 até o 14+). */
private fun loadThumb(context: Context, uri: Uri): ImageBitmap? = try {
    val bmp = if (Build.VERSION.SDK_INT >= 29) {
        context.contentResolver.loadThumbnail(uri, Size(384, 384), null)
    } else {
        val id = ContentUris.parseId(uri)
        @Suppress("DEPRECATION")
        MediaStore.Video.Thumbnails.getThumbnail(
            context.contentResolver, id, MediaStore.Video.Thumbnails.MINI_KIND, null
        )
    }
    bmp?.asImageBitmap()
} catch (e: Exception) {
    null
}

// ---------- Pastas (lista) ----------

@Composable
private fun ColumnScope.FolderList(
    groups: List<Pair<String, List<VideoItem>>>,
    onOpen: (String) -> Unit
) {
    LazyColumn(Modifier.fillMaxWidth().weight(1f)) {
        items(groups, key = { it.first }) { (name, list) ->
            Row(
                Modifier
                    .fillMaxWidth()
                    .padding(vertical = 4.dp)
                    .clip(RoundedCornerShape(12.dp))
                    .background(Color.White)
                    .clickable { onOpen(name) }
                    .padding(14.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(name, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text("${list.size}", color = IosGray)
                Text("  ›", color = IosGray, fontSize = 20.sp)
            }
        }
    }
}

// ---------- Componentes ----------

@Composable
private fun Segmented(options: List<String>, selected: Int, onSelect: (Int) -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(9.dp))
            .background(IosSegmentBg)
            .padding(2.dp)
    ) {
        options.forEachIndexed { i, label ->
            Box(
                Modifier
                    .weight(1f)
                    .clip(RoundedCornerShape(7.dp))
                    .background(if (i == selected) Color.White else Color.Transparent)
                    .clickable { onSelect(i) }
                    .padding(vertical = 8.dp),
                contentAlignment = Alignment.Center
            ) {
                Text(
                    label,
                    fontWeight = if (i == selected) FontWeight.SemiBold else FontWeight.Normal
                )
            }
        }
    }
}

@Composable
private fun IosCard(content: @Composable ColumnScope.() -> Unit) {
    Column(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(Color.White)
            .padding(16.dp),
        content = content
    )
}

@Composable
private fun IosButton(text: String, enabled: Boolean = true, onClick: () -> Unit) {
    Button(
        onClick = onClick,
        enabled = enabled,
        shape = RoundedCornerShape(12.dp),
        colors = ButtonDefaults.buttonColors(containerColor = IosBlue),
        modifier = Modifier.fillMaxWidth()
    ) {
        Text(text, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
    }
}

@Composable
private fun BusyCard(text: String) {
    Box(
        Modifier
            .fillMaxSize()
            .background(Color(0x66000000)),
        contentAlignment = Alignment.Center
    ) {
        Column(
            Modifier
                .clip(RoundedCornerShape(14.dp))
                .background(Color.White)
                .padding(24.dp),
            horizontalAlignment = Alignment.CenterHorizontally
        ) {
            CircularProgressIndicator(color = IosBlue)
            Spacer(Modifier.height(12.dp))
            Text(text, fontSize = 15.sp)
        }
    }
}

private fun fmtSize(bytes: Long): String {
    val mb = bytes / 1024.0 / 1024.0
    return String.format(Locale("pt", "BR"), "%.1f MB", mb)
}
