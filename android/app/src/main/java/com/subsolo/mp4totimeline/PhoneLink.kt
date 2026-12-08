package com.subsolo.mp4totimeline

import java.io.File
import java.io.InputStream
import java.io.OutputStream
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Socket
import java.net.SocketTimeoutException
import java.net.URLDecoder
import java.net.URLEncoder

/**
 * Cliente do protocolo do plugin (core/src/phone_link.rs).
 * Texto simples, uma linha por comando:
 *   descoberta (UDP 47654): "MP4TT1 DISCOVER"  ->  "MP4TT1 HERE <tcp_port> <nome>"
 *   pareamento (TCP):       "MP4TT1 PAIR <codigo> <aparelho>"  ->  "OK <token>" | "ERR code"
 *   envio (TCP):            "MP4TT1 SEND <token> <tamanho> <nome>\n" + bytes  ->  "OK"
 */
object PhoneLink {

    const val MAGIC = "MP4TT1"
    const val UDP_PORT = 47654

    data class Found(val host: String, val tcpPort: Int, val pcName: String)

    /** Envia broadcast na LAN e devolve o primeiro plugin que responder. */
    fun discover(timeoutMs: Int = 2500): Found? {
        DatagramSocket().use { sock ->
            sock.broadcast = true
            sock.soTimeout = timeoutMs

            val probe = "$MAGIC DISCOVER".toByteArray()
            sock.send(
                DatagramPacket(probe, probe.size, InetAddress.getByName("255.255.255.255"), UDP_PORT)
            )

            val buf = ByteArray(256)
            val pkt = DatagramPacket(buf, buf.size)
            try {
                sock.receive(pkt)
            } catch (e: SocketTimeoutException) {
                return null
            }

            val parts = String(pkt.data, 0, pkt.length).trim().split(" ")
            if (parts.size < 3 || parts[0] != MAGIC || parts[1] != "HERE") return null
            val port = parts[2].toIntOrNull() ?: return null
            val name = parts.getOrNull(3)?.let { decode(it) } ?: "FL Studio"
            val host = pkt.address.hostAddress ?: return null
            return Found(host, port, name)
        }
    }

    /** Troca o código de 6 dígitos mostrado no plugin por um token persistente. */
    fun pair(host: String, port: Int, code: String, device: String): String {
        connect(host, port).use { s ->
            val out = s.getOutputStream()
            out.write("$MAGIC PAIR $code ${encode(device)}\n".toByteArray())
            out.flush()
            val resp = readLine(s)
            return when {
                resp.startsWith("OK ") -> resp.substring(3).trim()
                resp == "ERR code" -> throw IllegalStateException("Código incorreto")
                else -> throw IllegalStateException("Resposta inesperada: $resp")
            }
        }
    }

    /** Envia o arquivo. Lança exceção com "ERR auth" se o token não for mais válido. */
    fun send(
        host: String,
        port: Int,
        token: String,
        file: File,
        name: String,
        onProgress: (Long) -> Unit
    ) {
        connect(host, port).use { s ->
            val out = s.getOutputStream()
            out.write("$MAGIC SEND $token ${file.length()} ${encode(name)}\n".toByteArray())
            file.inputStream().use { input -> copy(input, out, onProgress) }
            out.flush()
            val resp = readLine(s)
            if (resp != "OK") throw IllegalStateException(resp)
        }
    }

    private fun connect(host: String, port: Int): Socket =
        Socket().apply {
            connect(InetSocketAddress(host, port), 4000)
            soTimeout = 30_000
        }

    private fun readLine(s: Socket): String =
        s.getInputStream().bufferedReader().readLine()
            ?: throw IllegalStateException("Sem resposta do plugin")

    private fun copy(input: InputStream, out: OutputStream, onProgress: (Long) -> Unit) {
        val buf = ByteArray(64 * 1024)
        var total = 0L
        while (true) {
            val n = input.read(buf)
            if (n < 0) break
            out.write(buf, 0, n)
            total += n
            onProgress(total)
        }
    }

    /** Codifica espaços como %20 (o plugin decodifica %XX). */
    fun encode(s: String): String = URLEncoder.encode(s, "UTF-8").replace("+", "%20")

    private fun decode(s: String): String = URLDecoder.decode(s, "UTF-8")
}
