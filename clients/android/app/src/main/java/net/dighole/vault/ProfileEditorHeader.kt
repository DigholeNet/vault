// SPDX-License-Identifier: MIT
package net.dighole.vault

import android.content.Context
import android.util.AttributeSet
import android.view.Gravity
import android.view.View
import android.widget.FrameLayout

/** Center the title in the window, even when the localized Save button is wider than Back. */
class ProfileEditorHeader(context: Context, attrs: AttributeSet) : FrameLayout(context, attrs) {
    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val back = findViewById<View>(R.id.action_back)
        val save = findViewById<View>(R.id.action_save)
        val title = findViewById<View>(R.id.profileEditorTitle)
        measureChild(back, widthMeasureSpec, heightMeasureSpec)
        measureChild(save, widthMeasureSpec, heightMeasureSpec)
        measureChild(title, widthMeasureSpec, heightMeasureSpec)

        val available = MeasureSpec.getSize(widthMeasureSpec) - paddingLeft - paddingRight
        val inset = maxOf(back.measuredWidth, save.measuredWidth)
        val stacked = title.measuredWidth + 2 * inset > available
        val alignment = if (stacked) Gravity.TOP else Gravity.CENTER_VERTICAL
        (back.layoutParams as LayoutParams).gravity = Gravity.START or alignment
        (save.layoutParams as LayoutParams).gravity = Gravity.END or alignment
        (title.layoutParams as LayoutParams).apply {
            gravity = if (stacked) Gravity.TOP or Gravity.CENTER_HORIZONTAL else Gravity.CENTER
            topMargin = if (stacked) maxOf(back.measuredHeight, save.measuredHeight) else 0
        }
        super.onMeasure(widthMeasureSpec, heightMeasureSpec)
    }
}
