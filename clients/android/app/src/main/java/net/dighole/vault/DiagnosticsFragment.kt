// SPDX-License-Identifier: MIT
package net.dighole.vault

import android.content.ClipData
import android.content.ClipboardManager
import android.content.res.ColorStateList
import android.graphics.Typeface
import android.os.Bundle
import java.util.regex.Pattern
import kotlin.math.roundToInt
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ImageView
import android.widget.RadioGroup
import android.widget.TextView
import androidx.core.view.children
import androidx.core.view.doOnPreDraw
import androidx.core.widget.doAfterTextChanged
import androidx.fragment.app.Fragment
import androidx.lifecycle.lifecycleScope
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.button.MaterialButton
import com.google.android.material.card.MaterialCardView
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.google.android.material.progressindicator.LinearProgressIndicator
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import net.dighole.vaultcore.uniffi.DiagnosticErrorKind
import net.dighole.vaultcore.uniffi.DiagnosticProbe
import net.dighole.vaultcore.uniffi.DiagnosticOperation
import net.dighole.vaultcore.uniffi.DiagnosticStage
import net.dighole.vaultcore.uniffi.DiagnosticState

class DiagnosticsFragment : Fragment() {
    private val model by lazy { androidx.lifecycle.ViewModelProvider(this)[DiagnosticsViewModel::class.java] }
    private var tab = 0
    private var logText = ""
    private var logUpdates: Job? = null
    private var logCopyFeedback: Job? = null
    private var logRender: Job? = null
    private var filteredLogs = ""
    private var renderedRows: DiagnosticsState? = null
    private var renderedQuery: LogQuery? = null
    private var clearingLogs = false
    private var expandedRun: Long? = null
    private val optional = setOf(DiagnosticStage.PING, DiagnosticStage.PING6)
    private val expanded = mutableSetOf<String>()
    private val labels = linkedMapOf(
        DiagnosticStage.DNS to R.string.check_dns, DiagnosticStage.TCP to R.string.check_tcp,
        DiagnosticStage.HTTPS to R.string.check_https, DiagnosticStage.DNS6 to R.string.check_dns6,
        DiagnosticStage.TCP6 to R.string.check_tcp6, DiagnosticStage.HTTPS6 to R.string.check_https6,
        DiagnosticStage.APPLICATION to R.string.check_app, DiagnosticStage.PING to R.string.check_ping,
        DiagnosticStage.PING6 to R.string.check_ping6
    )

    override fun onCreateView(inflater: LayoutInflater, container: ViewGroup?, state: Bundle?): View =
        inflater.inflate(R.layout.fragment_diagnostics, container, false)

    override fun onViewCreated(view: View, state: Bundle?) {
        tab = state?.getInt("tab") ?: tab
        val tabViews = listOf(
            view.findViewById<TextView>(R.id.tabChecks),
            view.findViewById<TextView>(R.id.tabRuntimeLogs)
        )
        view.findViewById<RecyclerView>(R.id.logScroll).apply {
            layoutManager = LinearLayoutManager(context)
            adapter = DiagnosticLogAdapter()
            itemAnimator = null
        }
        fun selectDiagnosticTab(index: Int) {
            if (index != tab) (activity as? MainActivity)?.dismissInputKeyboard()
            tab = index
            tabViews.forEachIndexed { position, textView ->
                val selected = position == tab
                textView.isSelected = selected
                textView.setTextColor(textView.context.getColor(
                    if (selected) R.color.vault_blue else R.color.vault_text_secondary
                ))
                textView.setTypeface(Typeface.create("sans-serif", if (selected) Typeface.BOLD else Typeface.NORMAL))
            }
            render()
            updateLogUpdates()
        }
        tabViews.forEachIndexed { index, textView ->
            textView.setOnClickListener { if (tab != index) selectDiagnosticTab(index) }
        }
        selectDiagnosticTab(tab.coerceIn(0, tabViews.lastIndex))
        view.findViewById<View>(R.id.testTargets).setOnClickListener {
            if (childFragmentManager.findFragmentByTag("targets") == null) {
                DiagnosticTargetsDialog().show(childFragmentManager, "targets")
            }
        }
        bindLogControls(view)
        view.findViewById<MaterialButton>(R.id.btnRunChecks).setOnClickListener {
            if (model.state.value.running) model.requestCancellation() else runChecks()
        }
        view.findViewById<MaterialButton>(R.id.btnClearLogs).setOnClickListener { confirmClearLogs() }
        view.findViewById<MaterialButton>(R.id.btnCopyLogs).setOnClickListener { copyLogs() }
        viewLifecycleOwner.lifecycleScope.launch {
            (requireContext().applicationContext as VaultApplication).vpnStatusEvents.collect {
                if (it !is VpnStatusEvent.TrafficStats) render()
            }
        }
        viewLifecycleOwner.lifecycleScope.launch { model.state.collect { render() } }
        viewLifecycleOwner.lifecycleScope.launch {
            model.state.collectLatest { state ->
                if (state.running && !state.cancelling) {
                    while (true) {
                        if (tab == 0 && !isHidden && isResumed) view.findViewById<TextView>(R.id.tvDiagnosticElapsed).text =
                            getString(R.string.elapsed, android.os.SystemClock.elapsedRealtime() - state.startedAt)
                        kotlinx.coroutines.delay(100)
                    }
                }
            }
        }
        render()
        updateLogUpdates()
    }

    private fun connected(): Boolean =
        (requireContext().applicationContext as VaultApplication).currentVpnStatus is VpnStatusEvent.Connected

    private fun render() {
        val root = view ?: return
        val state = model.state.value
        val snapshot = state.snapshot
        root.findViewById<View>(R.id.checksPanel).visibility = if (tab == 0) View.VISIBLE else View.GONE
        root.findViewById<View>(R.id.logsPanel).visibility = if (tab == 1) View.VISIBLE else View.GONE
        if (tab != 0 || isHidden) return
        renderSummary(root, state, connected())
        val resultVisibility = if (snapshot == null) View.GONE else View.VISIBLE
        root.findViewById<View>(R.id.checkGroup).visibility = resultVisibility
        root.findViewById<View>(R.id.checkHeading).visibility = resultVisibility
        if (!state.running && !state.cancelled && snapshot != null && expandedRun != state.startedAt) {
            expandedRun = state.startedAt
            if (labels.keys.none { it.name in expanded }) {
                snapshot.checks.firstOrNull { it.stage !in optional && it.state == DiagnosticState.FAILED }
                    ?.let { expanded.add(it.stage.name) }
            }
        }
        if (renderedRows !== state) {
            renderRows(root, state)
            renderedRows = state
        }
        root.findViewById<View>(R.id.tvDiagnosticPingNote).visibility =
            if (snapshot == null) View.GONE else View.VISIBLE
        root.findViewById<TextView>(R.id.tvDiagnosticDetails).apply {
            val changed = state.completedAt != null &&
                state.generation != (context.applicationContext as VaultApplication).vpnGeneration
            val guidance = when {
                changed -> getString(R.string.connection_changed)
                state.header == R.string.checks_failed && snapshot?.routeIssues.isNullOrEmpty() -> getString(R.string.compare_target)
                else -> null
            }
            val details = (listOfNotNull(guidance, state.error) + snapshot?.routeIssues.orEmpty() + snapshot?.routeUnavailable.orEmpty())
                .joinToString("\n")
            text = details
            visibility = if (details.isEmpty()) View.GONE else View.VISIBLE
        }
    }

    private fun renderSummary(root: View, state: DiagnosticsState, connected: Boolean) {
        val idle = state.startedAt == 0L
        val passed = !state.cancellationRequested && state.header == R.string.checks_passed
        val hasIssue = !idle && !state.running && !state.cancelled && !passed
        val failed = hasIssue && state.header == R.string.checks_failed
        val tint = when {
            idle || state.cancellationRequested -> R.color.vault_text_secondary
            failed -> R.color.vault_danger
            hasIssue -> R.color.vault_diagnostic_warning
            else -> R.color.vault_blue_dark
        }
        val snapshot = state.snapshot
        val tunnel = if (idle) connected else state.tunnel
        val profile = if (idle) (root.context.applicationContext as VaultApplication).activeProfileName else state.profileName
        root.findViewById<TextView>(R.id.diagnosticProfile).apply {
            text = profile
            visibility = if (tunnel && !profile.isNullOrBlank()) View.VISIBLE else View.GONE
        }
        root.findViewById<TextView>(R.id.diagnosticScope).setText(if (tunnel) R.string.vpn_scope else R.string.direct_scope)
        root.findViewById<TextView>(R.id.diagnosticTime).text = state.completedAt?.let {
            android.text.format.DateFormat.getTimeFormat(root.context).format(java.util.Date(it))
        }
        root.findViewById<MaterialButton>(R.id.testTargets).text = buildString {
            append(getString(R.string.test_targets))
            if (snapshot != null) append(" · ${snapshot.domains.size}")
        }
        bindSummaryTitle(root, state, connected, idle, failed)
        bindSummaryIcon(root, state, idle, passed, hasIssue, tint)
        bindSummaryProgress(root, state, idle, hasIssue, connected)
        renderRunButton(root, state, idle, connected)
    }

    private fun bindSummaryTitle(root: View, state: DiagnosticsState, connected: Boolean, idle: Boolean, failed: Boolean) {
        val snapshot = state.snapshot
        root.findViewById<TextView>(R.id.tvDiagnosticSummary).apply {
            setText(when {
                idle -> R.string.connection_check_title
                state.cancelling -> R.string.checks_cancelling
                state.cancelled -> R.string.checks_cancelled
                state.routeProblem == RouteProblem.MISMATCH -> R.string.route_mismatch
                state.routeProblem == RouteProblem.UNAVAILABLE -> R.string.route_missing
                else -> state.header
            })
            if (state.running && !state.cancelling) {
                labels[snapshot?.activeStage]?.let { text = listOf(getString(R.string.checking_stage), getString(it)).joinToString(" · ") }
            } else if (failed && state.routeProblem == null) {
                failedStage(state)?.let { text = it }
            }
        }
    }

    private fun failedStage(state: DiagnosticsState): String? {
        val snapshot = state.snapshot ?: return null
        val problem = snapshot.checks.firstOrNull { it.stage !in optional && it.state == DiagnosticState.FAILED } ?: return null
        val label = labels[problem.stage] ?: return null
        val failures = snapshot.probes.filter { it.request.stage == problem.stage && !it.succeeded }
        val timedOut = failures.isNotEmpty() && failures.all { it.errorKind == DiagnosticErrorKind.TIMEOUT }
        val reason = getString(if (timedOut) R.string.check_timeout else R.string.diagnostic_row_failed)
        val domain = failures.map { it.request.domain }.distinct().singleOrNull()?.takeIf { it.isNotBlank() }
        return listOfNotNull(getString(label), reason, domain).joinToString(" · ")
    }

    private fun bindSummaryIcon(root: View, state: DiagnosticsState, idle: Boolean, passed: Boolean, hasIssue: Boolean, tint: Int) {
        root.findViewById<View>(R.id.diagnosticSummarySpinner).visibility =
            if (state.running) View.VISIBLE else View.GONE
        root.findViewById<ImageView>(R.id.diagnosticSummaryIcon).apply {
            visibility = if (state.running) View.INVISIBLE else View.VISIBLE
            setImageResource(when {
                passed -> R.drawable.ic_check
                hasIssue -> R.drawable.ic_error
                else -> R.drawable.ic_info
            })
            val iconTint = when {
                idle || state.cancelled -> R.color.vault_text_secondary
                passed -> R.color.vault_blue
                else -> tint
            }
            imageTintList = ColorStateList.valueOf(context.getColor(iconTint))
            val surface = when {
                idle || state.cancelled -> R.color.vault_surface_muted
                hasIssue && !passed && state.header == R.string.checks_failed -> R.color.vault_failure_surface
                hasIssue -> R.color.vault_diagnostic_warning_surface
                else -> R.color.vault_indigo_soft
            }
            background = android.graphics.drawable.GradientDrawable().apply {
                cornerRadius = 12 * resources.displayMetrics.density
                setColor(context.getColor(surface))
            }
        }
    }

    private fun renderRunButton(root: View, state: DiagnosticsState, idle: Boolean, connected: Boolean) {
        root.findViewById<MaterialButton>(R.id.btnRunChecks).apply {
            isEnabled = !state.cancelling
            val surfaceColor = when {
                state.cancelling -> R.color.vault_surface_muted
                state.running -> R.color.vault_indigo_soft
                else -> R.color.vault_action
            }
            val contentColor = when {
                state.cancelling -> R.color.vault_text_secondary
                state.running -> R.color.vault_blue_dark
                else -> android.R.color.white
            }
            backgroundTintList = ColorStateList.valueOf(context.getColor(surfaceColor))
            setIconResource(if (state.running) 0 else R.drawable.ic_diagnostics)
            iconTint = ColorStateList.valueOf(context.getColor(contentColor))
            setTextColor(context.getColor(contentColor))
            setText(when {
                state.cancelling -> R.string.checks_cancelling
                state.running -> R.string.cancel_checks
                !idle -> R.string.run_again
                connected -> R.string.run_diagnostics
                else -> R.string.diagnostic_start_direct
            })
        }
    }

    private fun bindSummaryProgress(root: View, state: DiagnosticsState, idle: Boolean, hasIssue: Boolean, connected: Boolean) {
        val snapshot = state.snapshot
        val count = snapshot?.plannedChecks?.size ?: 0
        val required = snapshot?.plannedChecks.orEmpty().count { it !in optional }
        root.findViewById<TextView>(R.id.tvDiagnosticElapsed).apply {
            text = when {
                idle && connected -> getString(R.string.checks_intro)
                idle -> getString(R.string.diagnostic_offline_detail)
                state.cancelling -> ""
                state.cancelled -> getString(R.string.checks_cancelled_detail)
                state.running -> getString(R.string.elapsed, android.os.SystemClock.elapsedRealtime() - state.startedAt)
                snapshot == null -> ""
                hasIssue && snapshot.checks.none { it.stage !in optional && it.state == DiagnosticState.FAILED } ->
                    if (state.routeProblem == null) getString(R.string.checks_cancelled_detail) else ""
                hasIssue -> getString(R.string.diagnostic_summary_partial,
                    snapshot.checks.count { it.stage !in optional && it.state == DiagnosticState.PASSED }, required,
                    snapshot.checks.count { it.stage !in optional && it.state == DiagnosticState.FAILED })
                else -> resources.getQuantityString(
                    R.plurals.diagnostic_summary_success, required, required, state.elapsedMs / 1000.0
                )
            }
            visibility = if (text.isEmpty()) View.GONE else View.VISIBLE
            setTextColor(context.getColor(R.color.vault_text_secondary))
        }
        root.findViewById<LinearProgressIndicator>(R.id.diagnosticProgress).apply {
            visibility = if (state.running && !state.cancelling && count > 0) View.VISIBLE else View.GONE
            max = count.coerceAtLeast(1)
            progress = snapshot?.checks?.size ?: 0
        }
    }

    private data class ResultRow(
        val key: String,
        val title: String,
        val summary: String,
        val state: DiagnosticState?,
        val probes: List<DiagnosticProbe>,
        val byDomain: Boolean = false
    )

    private fun renderRows(root: View, state: DiagnosticsState) {
        val rows = root.findViewById<LinearLayout>(R.id.diagnosticRows)
        rows.removeAllViews()
        val snapshot = state.snapshot ?: return
        state.routeProblem?.let { problem ->
            val mismatch = problem == RouteProblem.MISMATCH
            addRow(rows, ResultRow(
                "route", getString(R.string.tunnel_route),
                getString(if (mismatch) R.string.route_differs else R.string.route_unverified),
                if (mismatch) DiagnosticState.FAILED else null, emptyList()
            ))
        }
        val probesByStage = snapshot.probes.groupBy { it.request.stage }
        val stages = labels.filterKeys { it in snapshot.plannedChecks }
        stages.forEach { (stage, label) ->
            if (stage == stages.keys.firstOrNull { it in optional }) addSection(rows, R.string.additional_checks)
            if (stage in optional && "pingGroup" !in expanded) return@forEach
            val check = snapshot.checks.firstOrNull { it.stage == stage }
            val summary = when {
                state.running && !state.cancelling && snapshot.activeStage == stage && check == null -> getString(R.string.checking)
                check == null || check.attempted == 0u -> getString(R.string.not_measured)
                else -> getString(R.string.probe_detail, check.passed.toLong(), check.attempted.toLong(),
                    if (check.sampleCount > 0u) "${check.durationMs} ms" else "—")
            }
            addRow(rows, ResultRow(stage.name, getString(label), summary, check?.state, probesByStage[stage].orEmpty()))
        }
        if (!state.running) {
            val probesByDomain = snapshot.probes.groupBy { it.request.domain }
            if (snapshot.domainStates.isNotEmpty()) addSection(rows, R.string.target_details)
            if ("domainGroup" !in expanded) return
            snapshot.domainStates.forEach { domain ->
                val label = when (domain.state) {
                    DiagnosticState.PASSED -> R.string.diagnostic_row_passed
                    DiagnosticState.FAILED -> R.string.diagnostic_row_failed
                    DiagnosticState.INCOMPLETE -> R.string.not_measured
                }
                addRow(rows, ResultRow(domain.domain, domain.domain, getString(label), domain.state,
                    probesByDomain[domain.domain].orEmpty(), byDomain = true))
            }
        }
    }

    private fun addSection(rows: LinearLayout, title: Int) {
        val inset = (16 * resources.displayMetrics.density).toInt()
        rows.addView(TextView(rows.context).apply {
            val key = if (title == R.string.additional_checks) "pingGroup" else "domainGroup"
            val open = key in expanded
            setText(title)
            isFocusable = true
            stateDescription = getString(if (open) R.string.diagnostic_expanded else R.string.diagnostic_collapsed)
            setCompoundDrawablesRelativeWithIntrinsicBounds(0, 0, if (open) 0 else R.drawable.ic_chevron, 0)
            setOnClickListener {
                if (!expanded.add(key)) expanded.remove(key)
                view?.let { renderRows(it, model.state.value) }
            }
            setTextAppearance(R.style.TextAppearance_Vault_SectionTitle)
            setPadding(inset, inset, inset, inset)
            setBackgroundColor(context.getColor(R.color.vault_surface_muted))
            setTextColor(context.getColor(R.color.vault_text))
            isAccessibilityHeading = true
        })
    }

    private fun addRow(rows: LinearLayout, result: ResultRow) {
        val row = layoutInflater.inflate(R.layout.diagnostic_row, rows, false) as MaterialCardView
        if (result.state == DiagnosticState.FAILED && optional.none { it.name == result.key }) {
            row.setCardBackgroundColor(row.context.getColor(R.color.vault_failure_surface))
        }
        row.findViewById<TextView>(R.id.checkTitle).text = result.title
        row.findViewById<TextView>(R.id.checkSummary).apply {
            text = result.summary
            val color = if (result.state == DiagnosticState.FAILED) R.color.vault_danger else R.color.vault_text_secondary
            setTextColor(context.getColor(color))
        }
        val canExpand = result.probes.isNotEmpty()
        row.findViewById<View>(R.id.checkChevron).visibility = if (canExpand) View.VISIBLE else View.GONE
        if (canExpand) {
            row.findViewById<View>(R.id.checkHeader).apply {
                isFocusable = true
                setOnClickListener {
                    if (!expanded.add(result.key)) expanded.remove(result.key)
                    bindRowExpansion(row, result)
                }
            }
        }
        bindRowExpansion(row, result)
        rows.addView(row)
    }

    private fun rowTint(state: DiagnosticState?): Int = when (state) {
        DiagnosticState.PASSED -> R.color.vault_blue
        DiagnosticState.FAILED -> R.color.vault_danger
        else -> R.color.vault_text_secondary
    }

    private fun bindRowExpansion(row: MaterialCardView, result: ResultRow) {
        val isExpanded = result.probes.isNotEmpty() && result.key in expanded
        row.findViewById<View>(R.id.checkHeader).stateDescription = if (result.probes.isEmpty()) null else
            getString(if (isExpanded) R.string.diagnostic_expanded else R.string.diagnostic_collapsed)
        row.findViewById<View>(R.id.checkChevron).rotation = if (isExpanded) 90f else 0f
        row.findViewById<ImageView>(R.id.checkIcon).apply {
            if (result.key == "route" && result.state == null) {
                setImageResource(R.drawable.ic_info)
                imageTintList = ColorStateList.valueOf(context.getColor(R.color.vault_diagnostic_warning))
                return@apply
            }
            setImageResource(when (result.state) {
                DiagnosticState.PASSED -> R.drawable.ic_check
                DiagnosticState.FAILED -> R.drawable.ic_error
                else -> R.drawable.ic_diagnostic_skipped
            })
            imageTintList = ColorStateList.valueOf(context.getColor(rowTint(result.state)))
        }
        row.findViewById<View>(R.id.checkDetails).visibility = if (isExpanded) View.VISIBLE else View.GONE
        val details = row.findViewById<LinearLayout>(R.id.checkProbeLines)
        if (isExpanded && details.childCount == 0) {
            result.probes.forEach { probe ->
                val detailed = result.byDomain || !probe.succeeded || probe.request.operation is DiagnosticOperation.Ping
                val label = if (detailed) probeDetail(probe) else probe.request.domain
                addProbeLine(details, label, probe.durationMs, !probe.succeeded)
                probe.tlsDurationMs?.let { addProbeLine(details, getString(R.string.diagnostic_tls_handshake), it) }
            }
        }
    }

    private fun addProbeLine(details: LinearLayout, label: String, duration: ULong, failed: Boolean = false) {
        val line = layoutInflater.inflate(R.layout.diagnostic_probe_line, details, false)
        line.findViewById<TextView>(R.id.probeLineLabel).apply {
            text = label
            if (failed) setTextColor(context.getColor(R.color.vault_danger))
        }
        line.findViewById<TextView>(R.id.probeLineTime).text = "$duration ms"
        details.addView(line)
    }

    private fun probeDetail(probe: DiagnosticProbe): String {
        val target = when (val operation = probe.request.operation) {
            is DiagnosticOperation.Dns -> "${operation.server}: "
            is DiagnosticOperation.Tcp -> "${operation.address}:${operation.port} · "
            is DiagnosticOperation.Https -> operation.address?.let { "$it:443 · " }.orEmpty()
            is DiagnosticOperation.Ping -> "${operation.address} seq=${operation.sequence} size=${operation.packetSize} · "
            DiagnosticOperation.Route -> ""
        }
        return "${probe.request.domain} · $target${probe.detail}"
    }

    private fun runChecks() {
        (activity as? MainActivity)?.dismissInputKeyboard()
        expanded.clear()
        model.run(requireContext())
    }

    private fun copyLogs() {
        val root = view ?: return
        requireContext().getSystemService(ClipboardManager::class.java)
            .setPrimaryClip(ClipData.newPlainText(getString(R.string.runtime_logs), filteredLogs))
        val hint = root.findViewById<TextView>(R.id.tvLogHint)
        hint.setText(R.string.diagnostic_logs_copied)
        val tint = root.context.getColor(R.color.vault_blue)
        hint.setTextColor(tint)
        val copiedIcon = androidx.appcompat.content.res.AppCompatResources.getDrawable(root.context, R.drawable.ic_check)?.mutate()?.apply {
            val size = (16 * resources.displayMetrics.density).roundToInt()
            setBounds(0, 0, size, size)
            setTint(tint)
        }
        hint.setCompoundDrawablesRelative(copiedIcon, null, null, null)
        logCopyFeedback?.cancel()
        logCopyFeedback = viewLifecycleOwner.lifecycleScope.launch {
            delay(2000)
            hint.setText(logQuery(root).hint)
            hint.setTextColor(root.context.getColor(R.color.vault_text_secondary))
            hint.setCompoundDrawablesRelative(null, null, null, null)
        }
    }

    private fun showLogState(root: View, message: Int?, loading: Boolean = false) {
        root.findViewById<View>(R.id.logState).visibility = if (message == null) View.GONE else View.VISIBLE
        root.findViewById<View>(R.id.logScroll).visibility = if (message == null) View.VISIBLE else View.INVISIBLE
        root.findViewById<View>(R.id.logProgress).visibility = if (loading) View.VISIBLE else View.GONE
        if (message != null) root.findViewById<TextView>(R.id.tvLogState).setText(message)
    }

    private fun bindLogControls(root: View) {
        val field = root.findViewById<EditText>(R.id.logSearch)
        val clear = root.findViewById<View>(R.id.clearLogSearch)
        fun applyFilter() {
            if (clearingLogs || renderedQuery == null) return
            root.findViewById<View>(R.id.btnCopyLogs).isEnabled = false
            displayLogs(root, logText, searching = true)
        }
        clear.setOnClickListener { field.text.clear() }
        field.doAfterTextChanged {
            clear.visibility = if (it.isNullOrEmpty()) View.GONE else View.VISIBLE
            applyFilter()
        }
        field.setOnEditorActionListener { _, action, _ ->
            val search = action == android.view.inputmethod.EditorInfo.IME_ACTION_SEARCH
            if (search) (activity as? MainActivity)?.dismissInputKeyboard()
            search
        }
        root.findViewById<RadioGroup>(R.id.logSources).apply {
            setOnCheckedChangeListener { group, checked ->
                group.children.filterIsInstance<TextView>().forEach { label ->
                    val selected = label.id == checked
                    label.isSelected = selected
                    label.setTextColor(context.getColor(if (selected) R.color.vault_blue else R.color.vault_text_secondary))
                    label.setTypeface(Typeface.DEFAULT, if (selected) Typeface.BOLD else Typeface.NORMAL)
                }
                applyFilter()
            }
            check(R.id.logAll)
        }
    }

    private data class LogQuery(val text: String, val source: LogSource) {
        val filtered get() = text.isNotEmpty() || source != LogSource.ALL
        val hint get() = if (filtered) R.string.filtered_log_hint else R.string.log_selection_hint
    }

    private fun logQuery(root: View): LogQuery {
        val source = when (root.findViewById<RadioGroup>(R.id.logSources).checkedRadioButtonId) {
            R.id.logTunnel -> LogSource.TUNNEL
            R.id.logApp -> LogSource.APP
            else -> LogSource.ALL
        }
        return LogQuery(root.findViewById<EditText>(R.id.logSearch).text.toString().trim(), source)
    }

    /** Poll only while the log tab is visible; unchanged content never resets selection or scroll. */
    private fun updateLogUpdates() {
        val visible = view != null && isResumed && !isHidden && tab == 1 && !clearingLogs
        if (!visible) { logUpdates?.cancel(); logUpdates = null; return }
        if (logUpdates?.isActive == true) return
        if (renderedQuery == null) view?.let { showLogState(it, R.string.diagnostic_logs_loading, loading = true) }
        logUpdates = viewLifecycleOwner.lifecycleScope.launch {
            while (isActive) {
                if (logRender?.isActive != true) refreshLogs(false)
                delay(1000)
            }
        }
    }

    private fun displayLogs(root: View, content: String, searching: Boolean = false) {
        val query = logQuery(root)
        val list = root.findViewById<RecyclerView>(R.id.logScroll)
        logRender?.cancel()
        logRender = viewLifecycleOwner.lifecycleScope.launch {
            if (searching) delay(150)
            val (filtered, blocks) = withContext(Dispatchers.Default) {
                val matches = filterDiagnosticLogs(content, query.text, query.source)
                matches to logBlocks(matches)
            }
            if (query != logQuery(root)) {
                displayLogs(root, content, searching = true)
                return@launch
            }
            if (!searching && list.hasSelection()) return@launch
            val followTail = renderedQuery != query || !list.canScrollVertically(1)
            logText = content
            filteredLogs = filtered
            if (renderedQuery?.hint != query.hint && logCopyFeedback?.isActive != true) {
                root.findViewById<TextView>(R.id.tvLogHint).setText(query.hint)
            }
            renderedQuery = query
            (list.adapter as DiagnosticLogAdapter).submit(blocks, query.text)
            if (followTail && blocks.isNotEmpty()) {
                list.scrollToPosition(blocks.lastIndex)
                // The final block may be taller than the viewport.
                list.doOnPreDraw {
                    val last = list.layoutManager?.findViewByPosition(blocks.lastIndex) ?: return@doOnPreDraw
                    list.scrollBy(0, (last.bottom + list.paddingBottom - list.height).coerceAtLeast(0))
                }
            }
            root.findViewById<MaterialButton>(R.id.btnCopyLogs).apply {
                setText(if (query.filtered) R.string.copy_results else R.string.copy_all_logs)
                isEnabled = filtered.isNotEmpty()
            }
            root.findViewById<View>(R.id.btnClearLogs).isEnabled = content.isNotEmpty()
            val message = when {
                content.isEmpty() -> R.string.no_logs
                filtered.isEmpty() -> R.string.no_matching_logs
                else -> null
            }
            showLogState(root, message)
        }
    }

    private fun RecyclerView.hasSelection() = children.filterIsInstance<TextView>().any {
        it.selectionStart >= 0 && it.selectionStart != it.selectionEnd
    }

    private suspend fun refreshLogs(clear: Boolean) {
        try {
            val content = if (clear) VaultFileLogger.clearAndRead() else VaultFileLogger.readLogs()
            val root = view ?: return
            val query = logQuery(root)
            if (clear || (logRender?.isActive != true && (content != logText || query != renderedQuery))) {
                displayLogs(root, content, searching = false)
            }
        } catch (cancelled: CancellationException) { throw cancelled
        } catch (_: Exception) {
            renderedQuery = null
            view?.let {
                showLogState(it, R.string.error_logs)
                it.findViewById<MaterialButton>(R.id.btnCopyLogs).isEnabled = false
                it.findViewById<MaterialButton>(R.id.btnClearLogs).isEnabled = false
            }
        }
    }

    private fun confirmClearLogs() {
        MaterialAlertDialogBuilder(requireContext())
            .setTitle(R.string.clear_runtime_logs_title)
            .setMessage(R.string.clear_runtime_logs_message)
            .setNegativeButton(R.string.cancel_description, null)
            .setPositiveButton(R.string.clear_all_logs) { _, _ -> clearLogs() }
            .show()
    }

    private fun clearLogs() {
        if (clearingLogs) return
        clearingLogs = true
        logRender?.cancel()
        renderedQuery = null
        logText = ""
        filteredLogs = ""
        (view?.findViewById<RecyclerView>(R.id.logScroll)?.adapter as? DiagnosticLogAdapter)?.submit(emptyList(), "")
        updateLogUpdates()
        view?.let { showLogState(it, R.string.diagnostic_logs_clearing, loading = true) }
        view?.findViewById<MaterialButton>(R.id.btnCopyLogs)?.isEnabled = false
        view?.findViewById<MaterialButton>(R.id.btnClearLogs)?.isEnabled = false
        viewLifecycleOwner.lifecycleScope.launch {
            try { refreshLogs(true) } finally {
                clearingLogs = false
                updateLogUpdates()
            }
        }
    }

    override fun onResume() { super.onResume(); updateLogUpdates() }
    override fun onPause() { logUpdates?.cancel(); logUpdates = null; super.onPause() }
    override fun onHiddenChanged(hidden: Boolean) {
        super.onHiddenChanged(hidden)
        if (!hidden) render()
        updateLogUpdates()
    }
    override fun onDestroyView() {
        logUpdates?.cancel()
        logUpdates = null
        logCopyFeedback?.cancel()
        logCopyFeedback = null
        logRender?.cancel()
        logRender = null
        renderedRows = null
        renderedQuery = null
        filteredLogs = ""
        logText = ""
        super.onDestroyView()
    }
    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putInt("tab", tab)
    }
}

internal enum class LogSource { ALL, APP, TUNNEL }

// Match only the source field in "[timestamp] [level] [source] message".
// Like Apple, group shared Rust records with tunnel service messages.
private val tunnelRecord = Pattern.compile("""^\[[^]\n]+] \[[^]\n]+] \[(?:rust|VaultVpnService|ne)]""")

internal fun filterDiagnosticLogs(text: String, query: String, source: LogSource = LogSource.ALL): String {
    if (source != LogSource.ALL) {
        val tag = tunnelRecord.matcher(text)
        return filterDiagnosticLogs(text, query).lineSequence()
            .filter { it.isNotEmpty() && tag.reset(it).lookingAt() == (source == LogSource.TUNNEL) }
            .joinToString("\n")
    }
    if (query.isBlank()) return text
    val matcher = Pattern.compile(query, Pattern.LITERAL or Pattern.CASE_INSENSITIVE or Pattern.UNICODE_CASE)
        .matcher(text)
    return buildString {
        var offset = 0
        while (matcher.find()) {
            if (matcher.start() < offset) continue
            val start = text.lastIndexOf('\n', matcher.start() - 1) + 1
            val end = text.indexOf('\n', matcher.end()).let { if (it < 0) text.length else it }
            if (isNotEmpty()) append('\n')
            append(text, start, end)
            offset = end + 1
        }
    }
}
