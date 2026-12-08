package com.subsolo.mp4totimeline

import android.app.Activity
import android.content.Intent
import android.content.SharedPreferences
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.OpenableColumns
import android.text.InputType
import android.view.Gravity
import android.view.View
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView
import java.io.File
import java.util.concurrent.Executors

class ShareActivity : Activity() {

    private val io = Executors.newSingleThreadExecutor()
    private val ui = Handler(Looper.getMainLooper())
    private lateinit var prefs: SharedPreferences
    private lateinit var panel: LinearLayout
    private lateinit var status: TextView

    private val host get() = prefs.getString("host", null)
    private val port get() = prefs.getInt("port", 0)
    private val token get() = prefs.getString("token", null)
    private val pcName get() = prefs.getString("pcName", "PC") ?: "PC"

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        prefs = getSharedPreferences("mp4tt", MODE_PRIVATE)

        status = TextView(this).apply {
            textSize = 16f
            gravity = Gravity.CENTER
        }
        panel = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER_HORIZONTAL
            setPadding(48, 96, 48, 48)
        }
        setContentView(panel)

        val incoming = incomingVideo()
        when {
            incoming != null -> ensurePaired { sendVideo(incoming) }
            else -> showHome()
        }
    }

    private fun incomingVideo(): Uri? {
        val i = intent ?: return null
        if (i.action != Intent.ACTION_SEND) return null
        return if (Build.VERSION.SDK_INT >= 33) {
            i.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
        } else {
            @Suppress("DEPRECATION")
            i.getParcelableExtra(Intent.EXTRA_STREAM)
        }
    }

    /** Tela inicial, aberta pelo ícone do app. */
    private fun showHome() {
        val paired = token != null
        val msg = if (paired) {
            "Pareado com $pcName.\nCompartilhe um vídeo MP4 pelo menu do Android para enviá-lo ao FL Studio."
        } else {
            "Ainda não pareado.\nAbra o FL Studio com o plugin e toque em Parear."
        }
        show(msg, listOf("Parear com o PC" to { ensurePaired {} }).takeIf { !paired }.orEmpty() +
                listOfNotNull(if (paired) "Esquecer este PC" to { forgetPc() } else null))
    }

    private fun forgetPc() {
        prefs.edit().remove("token").apply()
        showHome()
    }

    /** Garante host + token. Descobre o plugin e pede o código de 6 dígitos se preciso. */
    private fun ensurePaired(then: () -> Unit) {
        if (host != null && token != null) {
            then()
            return
        }
        // PC já conhecido (pareamento anterior): tenta o endereço salvo direto,
        // sem esperar a busca por broadcast.
        val savedHost = host
        if (savedHost != null && port != 0) {
            askCode(PhoneLink.Found(savedHost, port, pcName), then)
            return
        }
        show("Procurando o plugin na rede Wi-Fi...")
        io.execute {
            val found = PhoneLink.discover()
            ui.post {
                if (found == null) {
                    show(
                        "Plugin não encontrado.\nConfira se o FL Studio está aberto e o celular está no mesmo Wi-Fi.",
                        listOf("Tentar novamente" to { ensurePaired(then) })
                    )
                } else {
                    askCode(found, then)
                }
            }
        }
    }

    private fun askCode(found: PhoneLink.Found, then: () -> Unit) {
        val input = EditText(this).apply {
            hint = "Código de 6 dígitos"
            inputType = InputType.TYPE_CLASS_NUMBER
        }
        show(
            "${found.pcName} encontrado.\nDigite o código exibido no plugin:",
            listOf("Parear" to {
                val code = input.text.toString().trim()
                pairWith(found, code, then)
            }),
            extra = input
        )
    }

    private fun pairWith(found: PhoneLink.Found, code: String, then: () -> Unit) {
        show("Pareando...")
        io.execute {
            try {
                val t = PhoneLink.pair(found.host, found.tcpPort, code, android.os.Build.MODEL)
                prefs.edit()
                    .putString("host", found.host)
                    .putInt("port", found.tcpPort)
                    .putString("pcName", found.pcName)
                    .putString("token", t)
                    .apply()
                ui.post(then)
            } catch (e: Exception) {
                ui.post {
                    show(
                        e.message ?: "Erro no pareamento",
                        listOf("Tentar novamente" to { ensurePaired(then) })
                    )
                }
            }
        }
    }

    private fun sendVideo(uri: Uri) {
        val name = displayName(uri) ?: "video.mp4"
        show("Preparando $name...")
        io.execute {
            val tmp = File(cacheDir, "outgoing.mp4")
            try {
                contentResolver.openInputStream(uri)!!.use { i ->
                    tmp.outputStream().use { o -> i.copyTo(o) }
                }

                var lastUi = 0L
                PhoneLink.send(host!!, port, token!!, tmp, name) { sent ->
                    val now = System.currentTimeMillis()
                    if (now - lastUi > 250) {
                        lastUi = now
                        ui.post { status.text = "Enviando $name... ${sent / 1024 / 1024} MB" }
                    }
                }

                ui.post {
                    show("Enviado! O áudio aparecerá no plugin.")
                    ui.postDelayed({ finish() }, 1500)
                }
            } catch (e: Exception) {
                val msg = e.message ?: "erro desconhecido"
                if (msg.contains("ERR auth")) {
                    // Token revogado ou plugin reiniciado sem ele: pede novo pareamento
                    prefs.edit().remove("token").apply()
                }
                ui.post {
                    show(
                        "Falha ao enviar: $msg",
                        listOf("Tentar novamente" to { sendVideo(uri) },
                               "Fechar" to { finish() })
                    )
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

    /** Mostra mensagem, um campo opcional e botões na tela. */
    private fun show(
        message: String,
        actions: List<Pair<String, () -> Unit>> = emptyList(),
        extra: View? = null
    ) {
        panel.removeAllViews()
        status.text = message
        panel.addView(status)
        extra?.let { panel.addView(it) }
        for ((label, action) in actions) {
            panel.addView(Button(this).apply {
                text = label
                setOnClickListener { action() }
            })
        }
    }

    override fun onDestroy() {
        io.shutdownNow()
        super.onDestroy()
    }
}
