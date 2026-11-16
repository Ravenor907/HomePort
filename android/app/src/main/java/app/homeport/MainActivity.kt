package app.homeport

import android.app.AlertDialog
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.util.TypedValue
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import androidx.appcompat.app.AppCompatActivity
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import kotlin.concurrent.thread

class MainActivity : AppCompatActivity() {
    private lateinit var store: Store
    private lateinit var list: LinearLayout
    private lateinit var status: TextView

    private val scan = registerForActivityResult(ScanContract()) { result ->
        result.contents?.let { pair(it) }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        store = Store(this)

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(28), dp(20), dp(20))
        }
        root.addView(TextView(this).apply {
            text = "Homeport"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 28f)
            setTypeface(typeface, Typeface.BOLD)
        })
        root.addView(TextView(this).apply {
            text = "Your PCs"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            setPadding(0, dp(16), 0, dp(8))
        })
        list = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        root.addView(list)
        root.addView(Button(this).apply {
            text = "Add PC — scan code"
            setOnClickListener {
                scan.launch(ScanOptions().apply {
                    setDesiredBarcodeFormats(ScanOptions.QR_CODE)
                    setPrompt("On the PC, run: homeport pair")
                    setBeepEnabled(false)
                    setOrientationLocked(false)
                })
            }
        })
        root.addView(Button(this).apply {
            text = "Add PC — type code"
            setOnClickListener { typeCode() }
        })
        status = TextView(this).apply { setPadding(0, dp(16), 0, 0) }
        root.addView(status)
        val scroller = ScrollView(this).apply { addView(root) }
        // Keep content clear of the status and navigation bars.
        androidx.core.view.ViewCompat.setOnApplyWindowInsetsListener(scroller) { v, insets ->
            val bars = insets.getInsets(androidx.core.view.WindowInsetsCompat.Type.systemBars())
            v.setPadding(bars.left, bars.top, bars.right, bars.bottom)
            insets
        }
        setContentView(scroller)
        // A pairing code can also arrive in the launch intent (used by tests and
        // by "share to Homeport"); it still goes through the normal pairing check.
        intent.getStringExtra("pairCode")?.let { pair(it) }
    }

    override fun onResume() {
        super.onResume()
        refresh()
    }

    private fun refresh() {
        list.removeAllViews()
        val pcs = store.pcs()
        if (pcs.isEmpty()) {
            list.addView(TextView(this).apply {
                text = "No PCs yet. On your PC, open a terminal and run  homeport pair , then scan the code."
                setPadding(0, dp(8), 0, dp(16))
            })
        }
        for (pc in pcs) {
            list.addView(TextView(this).apply {
                text = pc.name
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 20f)
                setPadding(dp(16), dp(18), dp(16), dp(18))
                setBackgroundColor(Color.argb(30, 47, 111, 237))
                val lp = LinearLayout.LayoutParams(-1, -2)
                lp.bottomMargin = dp(8)
                layoutParams = lp
                setOnClickListener { open(pc) }
                setOnLongClickListener { confirmRemove(pc); true }
            })
        }
    }

    private fun open(pc: Pc) {
        startActivity(Intent(this, SessionActivity::class.java).putExtra("id", pc.id).putExtra("name", pc.name))
    }

    private fun confirmRemove(pc: Pc) {
        AlertDialog.Builder(this)
            .setTitle("Remove ${pc.name}?")
            .setMessage("To connect again you'll need to pair again. To block this phone on the PC too, run  homeport forget  there.")
            .setPositiveButton("Remove") { _, _ -> store.removePc(pc.id); refresh() }
            .setNegativeButton("Cancel", null)
            .show()
    }

    private fun typeCode() {
        val input = EditText(this).apply { hint = "homeport1:…" }
        AlertDialog.Builder(this)
            .setTitle("Pairing code")
            .setView(input)
            .setPositiveButton("Pair") { _, _ -> pair(input.text.toString()) }
            .setNegativeButton("Cancel", null)
            .show()
    }

    private fun pair(code: String) {
        status.text = "Pairing…"
        val name = deviceName()
        thread {
            try {
                val h = Core.client(store)
                val (id, pcName) = Core.pair(h, code.trim(), name).split("\n", limit = 2)
                store.savePc(Pc(id, pcName))
                runOnUiThread {
                    status.text = ""
                    Toast.makeText(this, "Paired with $pcName", Toast.LENGTH_LONG).show()
                    refresh()
                }
            } catch (e: Exception) {
                runOnUiThread { status.text = "Pairing didn't work: ${e.message}" }
            }
        }
    }

    private fun deviceName(): String =
        Settings.Global.getString(contentResolver, Settings.Global.DEVICE_NAME)
            ?: "${Build.MANUFACTURER} ${Build.MODEL}"

    private fun dp(v: Int) = (v * resources.displayMetrics.density).toInt()
}

