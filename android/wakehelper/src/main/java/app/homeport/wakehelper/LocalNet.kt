package app.homeport.wakehelper

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import java.net.Inet4Address
import java.net.InetAddress
import java.nio.ByteBuffer

object LocalNet {
    /**
     * The broadcast addresses (like 192.168.1.255) of the Wi-Fi and wired networks this device is on,
     * comma-separated, or null when it is on none (mobile data only), so nothing can be sent on a home network.
     */
    fun broadcasts(ctx: Context): String? {
        val cm = ctx.getSystemService(ConnectivityManager::class.java) ?: return null
        val out = linkedSetOf<String>()
        var local = false
        @Suppress("DEPRECATION")
        for (n in cm.allNetworks) {
            val caps = cm.getNetworkCapabilities(n) ?: continue
            if (!caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) &&
                !caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)
            ) continue
            local = true
            val lp = cm.getLinkProperties(n) ?: continue
            for (la in lp.linkAddresses) {
                val a = la.address as? Inet4Address ?: continue
                val prefix = la.prefixLength
                if (prefix !in 8..30 || a.isLoopbackAddress || a.isLinkLocalAddress) continue
                val ip = ByteBuffer.wrap(a.address).int
                val bcast = ip or (-1 ushr prefix)
                InetAddress.getByAddress(ByteBuffer.allocate(4).putInt(bcast).array()).hostAddress?.let { out += it }
            }
        }
        return if (local) out.joinToString(",") else null
    }
}
