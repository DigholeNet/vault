// SPDX-License-Identifier: MIT
package net.dighole.vault

import android.view.LayoutInflater
import android.view.ViewGroup
import android.widget.TextView
import androidx.recyclerview.widget.RecyclerView

// Bound both the number of paragraphs and the cost of wrapping one unusually long record.
private const val BLOCK_LINES = 64
private const val BLOCK_CHARS = 8192

internal fun logBlocks(text: String): List<String> = buildList {
    var start = 0
    var lines = 0
    var lineStart = 0
    while (lineStart < text.length) {
        val end = text.indexOf('\n', lineStart).let { if (it < 0) text.length else it }
        if (lines == BLOCK_LINES || (lines > 0 && end - start > BLOCK_CHARS)) {
            add(text.substring(start, lineStart - 1))
            start = lineStart
            lines = 0
        }
        while (end - start > BLOCK_CHARS) {
            var split = start + BLOCK_CHARS
            if (text[split].isLowSurrogate()) split--
            add(text.substring(start, split))
            start = split
        }
        lines++
        lineStart = end + 1
    }
    if (start < text.length) add(text.substring(start))
}

internal class DiagnosticLogAdapter : RecyclerView.Adapter<DiagnosticLogAdapter.Holder>() {
    class Holder(val label: TextView) : RecyclerView.ViewHolder(label)

    private var blocks = emptyList<String>()
    private var query = ""

    override fun getItemCount() = blocks.size

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): Holder {
        val label = LayoutInflater.from(parent.context).inflate(R.layout.diagnostic_log_block, parent, false)
        return Holder(label as TextView)
    }

    override fun onBindViewHolder(holder: Holder, position: Int) {
        holder.label.text = holder.label.context.styledLogs(blocks[position], query)
    }

    fun submit(next: List<String>, search: String) {
        val oldSize = blocks.size
        val shared = minOf(oldSize, next.size)
        var unchanged = 0
        if (search == query) {
            while (unchanged < shared && blocks[unchanged] == next[unchanged]) unchanged++
        }
        blocks = next
        query = search
        if (shared > unchanged) notifyItemRangeChanged(unchanged, shared - unchanged)
        if (oldSize > shared) notifyItemRangeRemoved(shared, oldSize - shared)
        if (next.size > shared) notifyItemRangeInserted(shared, next.size - shared)
    }
}
