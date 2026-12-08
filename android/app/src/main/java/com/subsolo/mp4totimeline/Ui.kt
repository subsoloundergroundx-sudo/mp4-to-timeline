package com.subsolo.mp4totimeline

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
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
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

// Paleta estilo iOS (tema claro)
private val IosBlue = Color(0xFF007AFF)
private val IosBg = Color(0xFFF2F2F7)
private val IosGray = Color(0xFF8E8E93)
private val IosSegmentBg = Color(0xFFE3E3E8)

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

@Composable
private fun LibraryScreen(a: ShareActivity) {
    var tab by rememberSaveable { mutableStateOf(0) }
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
        Segmented(listOf("Recentes", "Pastas"), tab) {
            tab = it
            folder = null
        }
        Spacer(Modifier.height(12.dp))

        if (!a.mediaGranted) {
            IosCard {
                Text("Permita o acesso aos vídeos para listar os MP4 do aparelho.")
                Spacer(Modifier.height(10.dp))
                IosButton(text = "Permitir acesso") { a.requestMedia() }
            }
        } else if (a.videos.isEmpty()) {
            Text("Nenhum MP4 encontrado no aparelho.", color = IosGray)
        } else if (tab == 0) {
            VideoList(a.videos.take(300)) { a.sendVideo(it) }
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
                VideoList(groups.firstOrNull { it.first == current }?.second.orEmpty()) {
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

@Composable
private fun ColumnScope.VideoList(videos: List<VideoItem>, onPick: (VideoItem) -> Unit) {
    LazyColumn(Modifier.fillMaxWidth().weight(1f)) {
        items(videos, key = { it.uri.toString() }) { v ->
            Row(
                Modifier
                    .fillMaxWidth()
                    .padding(vertical = 4.dp)
                    .clip(RoundedCornerShape(12.dp))
                    .background(Color.White)
                    .clickable { onPick(v) }
                    .padding(14.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column(Modifier.weight(1f)) {
                    Text(v.name, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(
                        "${fmtDate(v.dateAdded)} · ${fmtSize(v.sizeBytes)}",
                        color = IosGray,
                        fontSize = 13.sp
                    )
                }
                Text("  ›", color = IosGray, fontSize = 20.sp)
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

private fun fmtDate(seconds: Long): String =
    SimpleDateFormat("dd/MM/yyyy HH:mm", Locale("pt", "BR")).format(Date(seconds * 1000))

private fun fmtSize(bytes: Long): String {
    val mb = bytes / 1024.0 / 1024.0
    return String.format(Locale("pt", "BR"), "%.1f MB", mb)
}
