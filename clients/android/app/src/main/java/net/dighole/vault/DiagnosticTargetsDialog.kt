// SPDX-License-Identifier: MIT
package net.dighole.vault

import android.app.Dialog
import android.os.Bundle
import android.view.View
import android.widget.EditText
import android.widget.TextView
import androidx.appcompat.app.AlertDialog
import androidx.core.widget.doAfterTextChanged
import androidx.fragment.app.DialogFragment
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.lifecycleScope
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import net.dighole.vault.data.readProbeDomains
import net.dighole.vault.data.writeProbeDomains

/** Keep the snapshot visible while editing the targets for the next run. */
class DiagnosticTargetsDialog : DialogFragment() {
    private var draft: String? = null

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        draft?.let { outState.putString("draft", it) }
    }

    override fun onCreateDialog(savedInstanceState: Bundle?): Dialog {
        val model = ViewModelProvider(requireParentFragment())[DiagnosticsViewModel::class.java]
        val state = model.state.value
        val builder = MaterialAlertDialogBuilder(requireContext())
        val inflater = android.view.LayoutInflater.from(builder.context)
        val content = inflater.inflate(R.layout.dialog_diagnostic_targets, null)
        val domains = state.snapshot?.domains.orEmpty()
        content.findViewById<TextView>(R.id.runTargets).apply {
            visibility = if (domains.isEmpty()) View.GONE else View.VISIBLE
            content.findViewById<View>(R.id.runTargetsHeading).visibility = visibility
            text = domains.joinToString(", ")
        }
        builder.setCustomTitle(inflater.inflate(R.layout.diagnostic_targets_title, null))
            .setView(content)
            .setNegativeButton(R.string.cancel_description, null)
        if (state.running) {
            content.findViewById<View>(R.id.nextTargets).visibility = View.GONE
            return builder.create()
        }
        val dialog = builder.setPositiveButton(R.string.save_description, null).create()
        dialog.setOnShowListener {
            bindEditor(dialog, content, savedInstanceState?.getString("draft"))
        }
        return dialog
    }

    private fun bindEditor(dialog: AlertDialog, root: View, restored: String?) {
        val field = root.findViewById<EditText>(R.id.edtDiagnosticDomains)
        val help = root.findViewById<TextView>(R.id.tvProbeHelp)
        val reset = root.findViewById<View>(R.id.resetTargets)
        val save = dialog.getButton(AlertDialog.BUTTON_POSITIVE)
        var stored: String? = null
        fun validate() {
            val value = field.text.toString().trim()
            val valid = SettingsValidation.domains(value)
            help.setText(if (valid) R.string.probe_help else R.string.error_probe)
            help.setTextColor(root.context.getColor(if (valid) R.color.vault_text_secondary else R.color.vault_danger))
            save.isEnabled = stored != null && valid && value != stored
            isCancelable = stored == null || value == stored
        }
        field.isEnabled = false
        reset.isEnabled = false
        save.isEnabled = false
        field.doAfterTextChanged {
            if (stored != null) {
                draft = it.toString()
                validate()
            }
        }
        dialog.getButton(AlertDialog.BUTTON_NEGATIVE).setOnClickListener {
            if (isCancelable) {
                dismiss()
            } else {
                MaterialAlertDialogBuilder(requireContext())
                    .setMessage(R.string.dismiss_draft)
                    .setNegativeButton(R.string.cancel_description, null)
                    .setPositiveButton(R.string.discard_edit) { _, _ -> dismiss() }
                    .show()
            }
        }
        reset.setOnClickListener { field.setText("") }
        lifecycleScope.launch {
            try {
                stored = requireContext().readProbeDomains()
                field.setText(restored ?: stored)
                field.isEnabled = true
                reset.isEnabled = true
                validate()
            } catch (cancelled: CancellationException) { throw cancelled
            } catch (_: Exception) { help.setText(R.string.config_load_failed) }
        }
        save.setOnClickListener {
            val value = field.text.toString().trim()
            if (!SettingsValidation.domains(value)) return@setOnClickListener
            save.isEnabled = false
            field.isEnabled = false
            reset.isEnabled = false
            dialog.getButton(AlertDialog.BUTTON_NEGATIVE).isEnabled = false
            lifecycleScope.launch {
                try {
                    requireContext().writeProbeDomains(value)
                    dismissAllowingStateLoss()
                } catch (cancelled: CancellationException) { throw cancelled
                } catch (_: Exception) {
                    dialog.getButton(AlertDialog.BUTTON_NEGATIVE).isEnabled = true
                    field.isEnabled = true
                    reset.isEnabled = true
                    validate()
                    help.setText(R.string.config_save_failed)
                }
            }
        }
    }
}
