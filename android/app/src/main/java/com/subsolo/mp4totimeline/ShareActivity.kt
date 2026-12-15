package com.subsolo.mp4totimeline

import android.Manifest
import android.content.Intent
import android.content.SharedPreferences
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.OpenableColumns
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.ContextCompat
import java.io.File
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.util.concurrent.Executors

class ShareActivity : ComponentActivity() {

    private val io = Executors.newSingleThreadExecutor()
    private val ui = Handler(Looper.getMainLooper())
    private lateinit var prefs: SharedPreferences

    // Estado observado pela interface (Compose redesenha quando muda)
    var paired by mutableStateOf(false)
    var pcName by mutableStateOf("PC")
    var message by mutableStateOf<String?>(null)
    var busy by mutableStateOf<String?>(null)
    var searching by mutableStateOf(false)
    var discovered by mutableStateOf<PhoneLink.Found?>(null)
    var codeInput by mutableStateOf("")
    var mediaGranted by mutableStateOf(false)
    var videos by mutableStateOf<List<VideoItem>>(emptyList())
    var audio by mutableStateOf<List<VideoItem>>(emptyList())
    var updateBuild by mutableStateOf<Long?>(null)
    var updateNotes by mutableStateOf<String?>(null)
    var updating by mutableStateOf(false)
    /** Onda de cada pad (0..255 por coluna), vinda do plugin pelo PEAKS. */
    var padPeaks by mutableStateOf<List<IntArray>>(emptyList())
    /** IP do PC pelo cabo USB (ex.: 192.168.42.x). Vazio = usar o Wi-Fi. */
    var usbHost by mutableStateOf<String?>(null)
        private set

    fun saveUsbHost(ip: String) {
        val v = ip.trim().ifBlank { null }
        usbHost = v
        prefs.edit().putString("usbHost", v).apply()
    }

    // Thread própria para o PEAKS: não atrasa os toques de pad na fila do `io`.
    private val peaksIo = Executors.newSingleThreadScheduledExecutor()
    private var peaksSig = ""

    private var token: String? = null
    private var host: String? = null
    private var port = 0
    private var pendingShare: Uri? = null
    private var launchedBySend = false

    private val mediaPermissions: Array<String> =
        if (Build.VERSION.SDK_INT >= 33) {
            arrayOf(Manifest.permission.READ_MEDIA_VIDEO, Manifest.permission.READ_MEDIA_AUDIO)
        } else {
            arrayOf(Manifest.permission.READ_EXTERNAL_STORAGE)
        }

    private val permLauncher = registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { grants ->
        mediaGranted = grants.values.all { it }
        if (mediaGranted) loadLibrary()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        prefs = getSharedPreferences("mp4tt", MODE_PRIVATE)
        token = prefs.getString("token", null)
        host = prefs.getString("host", null)
        port = prefs.getInt("port", 0)
        pcName = prefs.getString("pcName", "PC") ?: "PC"
        usbHost = prefs.getString("usbHost", null)
        paired = token != null
        mediaGranted = mediaPermissions.all {
            ContextCompat.checkSelfPermission(this, it) == PackageManager.PERMISSION_GRANTED
        }

        pendingShare = incomingVideo()
        launchedBySend = pendingShare != null

        setContent { IosTheme { AppScreen(this) } }
        checkUpdate()
        // Pareamento rápido: sem pareamento, já procura o PC ao abrir o app.
        if (!paired) findPc()
        // Atualiza a onda dos pads a cada 3 s (o slice muda no plugin sem aviso).
        peaksIo.scheduleWithFixedDelay({ fetchPeaks() }, 0, 3, java.util.concurrent.TimeUnit.SECONDS)

        if (paired) {
            pendingShare?.let { sendUri(it) ; pendingShare = null }
            if (mediaGranted) loadLibrary()
        }
    }

    private fun incomingVideo(): Uri? {
        val i: Intent = intent ?: return null
        if (i.action != Intent.ACTION_SEND) return null
        return if (Build.VERSION.SDK_INT >= 33) {
            i.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
        } else {
            @Suppress("DEPRECATION")
            i.getParcelableExtra(Intent.EXTRA_STREAM)
        }
    }

    // ---------- Pareamento ----------

    /** Usa o PC salvo (sem esperar broadcast); senão procura na Wi-Fi. */
    fun findPc() {
        message = null
        val h = host
        if (h != null && port != 0) {
            discovered = PhoneLink.Found(h, port, pcName)
            return
        }
        searching = true
        io.execute {
            val f = PhoneLink.discover()
            ui.post {
                searching = false
                if (f == null) {
                    message = "Plugin não encontrado. Confira se o FL Studio está aberto e o celular está no mesmo Wi-Fi."
                } else {
                    discovered = f
                    pcName = f.pcName
                }
            }
        }
    }

    fun pairDiscovered() {
        val f = discovered ?: return
        val code = codeInput.trim()
        if (code.length != 6) {
            message = "Digite os 6 dígitos mostrados no plugin."
            return
        }
        busy = "Pareando..."
        message = null
        io.execute {
            try {
                val t = PhoneLink.pair(f.host, f.tcpPort, code, Build.MODEL)
                prefs.edit()
                    .putString("host", f.host)
                    .putInt("port", f.tcpPort)
                    .putString("pcName", f.pcName)
                    .putString("token", t)
                    .apply()
                ui.post {
                    token = t
                    host = f.host
                    port = f.tcpPort
                    pcName = f.pcName
                    paired = true
                    busy = null
                    codeInput = ""
                    discovered = null
                    refreshPeaks()
                    pendingShare?.let { sendUri(it); pendingShare = null }
                    if (mediaGranted) loadLibrary()
                }
            } catch (e: Exception) {
                ui.post {
                    busy = null
                    message = e.message ?: "Erro no pareamento"
                }
            }
        }
    }

    fun forgetPc() {
        prefs.edit().remove("token").apply()
        token = null
        paired = false
        discovered = null
        videos = emptyList()
    }

    // ---------- Biblioteca ----------

    fun requestMedia() = permLauncher.launch(mediaPermissions)

    fun loadLibrary() {
        io.execute {
            val list = MediaLibrary.loadMp4(applicationContext)
            val sounds = MediaLibrary.loadAudio(applicationContext)
            ui.post {
                videos = list
                audio = sounds
                mediaGranted = true
            }
        }
    }

    // ---------- Envio ----------

    fun sendVideo(item: VideoItem) = sendUri(item.uri, item.name)

    fun sendUri(uri: Uri, nameHint: String? = null) {
        val t = token ?: return
        val h = host ?: return
        message = null
        busy = "Preparando..."
        io.execute {
            val name = nameHint ?: displayName(uri) ?: "video.mp4"
            // Nome temporário com a extensão original (o PC decide o tipo pelo nome).
            val tmp = File(cacheDir, "outgoing_" + name.replace(Regex("[^A-Za-z0-9._-]"), "_"))
            try {
                contentResolver.openInputStream(uri)!!.use { i ->
                    tmp.outputStream().use { o -> i.copyTo(o) }
                }
                var lastUi = 0L
                PhoneLink.send(h, port, t, tmp, name) { sent ->
                    val now = System.currentTimeMillis()
                    if (now - lastUi > 250) {
                        lastUi = now
                        ui.post { busy = "Enviando $name... ${sent / 1024 / 1024} MB" }
                    }
                }
                ui.post {
                    busy = null
                    message = "Enviado! O áudio aparece no plugin."
                    if (launchedBySend) ui.postDelayed({ finish() }, 1500)
                }
            } catch (e: Exception) {
                val msg = e.message ?: "erro desconhecido"
                if (msg.contains("ERR auth")) {
                    // Token revogado: pede novo pareamento
                    prefs.edit().remove("token").apply()
                }
                ui.post {
                    busy = null
                    message = "Falha ao enviar: $msg"
                    if (msg.contains("ERR auth")) {
                        token = null
                        paired = false
                    }
                }
            } finally {
                tmp.delete()
            }
        }
    }

    private fun displayName(uri: Uri): String? =
        contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
            if (it.moveToFirst()) it.getString(0) else null
        }

    // ---------- Atualização do app ----------

    /** Consulta o release do GitHub em segundo plano; mostra o aviso se houver build mais novo. */
    fun checkUpdate() {
        io.execute {
            val remote = AppUpdater.remoteBuild() ?: return@execute
            val mine = AppUpdater.installedBuild(applicationContext)
            val notes = if (remote > mine) AppUpdater.fetchNotes() else null
            ui.post {
                updateBuild = if (remote > mine) remote else null
                updateNotes = notes
            }
        }
    }

    /** Baixa o APK do release e abre o instalador do Android (um toque para confirmar). */
    fun startUpdate() {
        if (updating) return
        updating = true
        io.execute {
            val apk = AppUpdater.download(applicationContext)
            ui.post {
                updating = false
                when {
                    apk == null -> message = "Não consegui baixar a atualização. Tente de novo."
                    !AppUpdater.canInstall(this) -> {
                        message = "Permita instalar apps deste aplicativo e toque em Atualizar de novo."
                        startActivity(AppUpdater.unknownSourcesSettings(this))
                    }
                    else -> startActivity(AppUpdater.installIntent(this, apk))
                }
            }
        }
    }

    /** Procura o PC pelo cabo USB em segundo plano e guarda o IP achado (sem o usuário digitar nada). */
    private var usbScanning = false
    private var usbWasPlugged = false

    /** Vigia o cabo: ao plugar, procura o PC e passa a usar o cabo; ao tirar, o toque volta pro Wi-Fi. */
    private val usbWatch = object : Runnable {
        override fun run() {
            val plugged = PhoneLink.hasUsb()
            val needScan = plugged && (!usbWasPlugged || usbHost.isNullOrBlank())
            if (needScan && !usbScanning) {
                usbScanning = true
                Thread {
                    val ip = PhoneLink.findUsbHost()
                    ui.post {
                        usbScanning = false
                        if (ip != null) saveUsbHost(ip)
                    }
                }.start()
            }
            usbWasPlugged = plugged
            ui.postDelayed(this, 2000)
        }
    }

    override fun onResume() {
        super.onResume()
        ui.post(usbWatch)
    }

    override fun onPause() {
        ui.removeCallbacks(usbWatch)
        super.onPause()
    }


    /** Toque de pad: UDP "P <token> <pad> <1|0>" para o plugin (sem resposta, sem fila). */
    fun padTouch(idx: Int, down: Boolean) {
        val t = token ?: return
        val h = host ?: return
        io.execute {
            try {
                DatagramSocket().use { s ->
                    val msg = "P $t $idx ${if (down) 1 else 0}".toByteArray()
                    // Cabo USB (se estiver plugado e o PC respondeu) tem prioridade; senão, Wi-Fi.
                    val target = usbHost?.takeIf { it.isNotBlank() && PhoneLink.hasUsb() } ?: h
                    s.send(DatagramPacket(msg, msg.size, InetAddress.getByName(target), 47655))
                }
            } catch (_: Exception) {
            }
        }
    }

    /** Busca a onda dos pads no plugin (roda na peaksIo). Silencioso se o PC não responder. */
    private fun fetchPeaks() {
        val t = token ?: return
        val h = host ?: return
        if (port == 0) return
        try {
            val p = PhoneLink.peaks(h, port, t)
            val sig = p.joinToString("|") { it.joinToString(",") }
            if (sig != peaksSig) {
                peaksSig = sig
                ui.post { padPeaks = p }
            }
        } catch (_: Exception) {
        }
    }

    fun refreshPeaks() {
        peaksIo.execute { fetchPeaks() }
    }

    override fun onDestroy() {
        peaksIo.shutdownNow()
        io.shutdownNow()
        super.onDestroy()
    }
}
