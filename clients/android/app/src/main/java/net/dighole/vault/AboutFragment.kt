// SPDX-License-Identifier: MIT
package net.dighole.vault

import android.content.Intent
import android.os.Bundle
import android.util.Log
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.TextView
import android.widget.Toast
import androidx.core.net.toUri
import androidx.fragment.app.Fragment

class AboutFragment : Fragment() {

    private lateinit var tvVersion: TextView
    private lateinit var tvWebsite: TextView

    override fun onCreateView(
        inflater: LayoutInflater,
        container: ViewGroup?,
        savedInstanceState: Bundle?
    ): View? {
        return inflater.inflate(R.layout.fragment_about, container, false)
    }

    override fun onViewCreated(view: View, savedInstanceState: Bundle?) {
        super.onViewCreated(view, savedInstanceState)

        tvVersion = view.findViewById(R.id.tvVersion)
        tvWebsite = view.findViewById(R.id.tvWebsite)

        try {
            val packageInfo = requireContext().packageManager.getPackageInfo(
                requireContext().packageName,
                android.content.pm.PackageManager.PackageInfoFlags.of(0)
            )
            val versionName = packageInfo.versionName
            tvVersion.text = getString(R.string.version_about_format, versionName, BuildConfig.GIT_BUILD_ID)
        } catch (_e: Exception) {
            Log.e("AboutFragment", "Failed to get version", _e)
            tvVersion.text = getString(R.string.version_unknown)
        }

        tvWebsite.setOnClickListener { openPage("") }
        view.findViewById<View>(R.id.licenseLink).setOnClickListener { openPage("/blob/main/LICENSE") }
        view.findViewById<View>(R.id.privacyLink).setOnClickListener { openPage("/blob/main/PRIVACY.md") }
    }

    private fun openPage(path: String) {
        try {
            val intent = Intent(
                Intent.ACTION_VIEW,
                "https://github.com/DigholeNet/vault$path".toUri()
            )
            startActivity(intent)
        } catch (_e: Exception) {
            Log.e("AboutFragment", "Failed to open browser", _e)
            Toast.makeText(requireContext(), R.string.no_browser, Toast.LENGTH_SHORT).show()
        }

    }

    companion object {
        fun newInstance() = AboutFragment()
    }
}
