package app.qldm

import android.content.Context
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import kotlinx.coroutines.flow.MutableStateFlow

/** What the downloads wait for */
enum class WaitsFor { Nothing, Network, Wifi }

/** Lets the downloads wait while there is no network, or only one that the user has excluded. */
class Network(private val app: App) {
    val waitsFor = MutableStateFlow(WaitsFor.Nothing)

    /** The interface of the connected VPN, if the app uses it */
    val vpn = MutableStateFlow<String?>(null)

    private class Found(val name: String?, val isVpn: Boolean, val isMobile: Boolean)

    private val all = HashMap<android.net.Network, Found>()

    private var isConnected = true
    private var isMetered = false

    fun watch() {
        val manager = app.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
        isConnected = manager.activeNetwork != null
        isMetered = manager.isActiveNetworkMetered
        decide()
        manager.registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
            override fun onCapabilitiesChanged(network: android.net.Network, found: NetworkCapabilities) {
                isConnected = true
                isMetered = !found.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
                decide()
            }

            override fun onLost(network: android.net.Network) {
                isConnected = false
                decide()
            }
        })
        // The queue cannot see these itself. The default of a request excludes VPNs.
        val every = NetworkRequest.Builder().removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN).build()
        manager.registerNetworkCallback(every, object : ConnectivityManager.NetworkCallback() {
            override fun onCapabilitiesChanged(network: android.net.Network, found: NetworkCapabilities) =
                change(network) {
                    val isVpn = found.hasTransport(NetworkCapabilities.TRANSPORT_VPN)
                    val isMobile = found.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) && found.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                    Found(it?.name, isVpn, isMobile && !isVpn)
                }

            override fun onLinkPropertiesChanged(network: android.net.Network, found: LinkProperties) =
                change(network) { Found(found.interfaceName, it?.isVpn == true, it?.isMobile == true) }

            override fun onLost(network: android.net.Network) = change(network) { null }
        })
    }

    @Synchronized
    private fun change(network: android.net.Network, to: (Found?) -> Found?) {
        val new = to(all[network])
        if (new == null) all -= network else all[network] = new
        val usable = all.filterValues { it.name != null }
        Core.setNetworks(usable.entries.joinToString("\n") { (network, it) -> "${network.networkHandle} ${it.isVpn} ${it.isMobile} ${it.name}" })
        vpn.value = usable.values.firstOrNull { it.isVpn }?.name
    }

    private var mobile: ConnectivityManager.NetworkCallback? = null

    /** Keeps mobile data connected next to Wi-Fi. The system disconnects it otherwise. */
    @Synchronized
    fun useMobile(on: Boolean) {
        if (on == (mobile != null)) return
        val manager = app.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
        val request = NetworkRequest.Builder().addTransportType(NetworkCapabilities.TRANSPORT_CELLULAR)
            .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET).build()
        mobile?.let(manager::unregisterNetworkCallback)
        mobile = if (on) ConnectivityManager.NetworkCallback().also { manager.requestNetwork(request, it) } else null
    }

    @Synchronized
    fun decide() {
        val now = when {
            !isConnected -> WaitsFor.Network
            app.prefs.onlyWifi && isMetered -> WaitsFor.Wifi
            else -> WaitsFor.Nothing
        }
        Core.hold(now != WaitsFor.Nothing)
        waitsFor.value = now
    }
}
