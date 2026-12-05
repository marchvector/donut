package dev.donut

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Typeface
import android.text.InputType
import android.view.GestureDetector
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import uniffi.donut_ffi.KeyMods
import uniffi.donut_ffi.Rgb
import uniffi.donut_ffi.TermKey
import uniffi.donut_ffi.TermSnapshot

/** Paints the core's snapshot and feeds the IME / hardware keys into the terminal. */
@SuppressLint("ViewConstructor")
class TerminalGridView(context: Context, private val controller: TerminalController) : View(context) {
    companion object { val BACKGROUND = Color.rgb(0x12, 0x12, 0x14) }

    private val density = resources.displayMetrics.scaledDensity
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply { typeface = Typeface.MONOSPACE; textSize = 13f * density }
    private val bold = Paint(paint).apply { typeface = Typeface.create(Typeface.MONOSPACE, Typeface.BOLD) }
    private val fill = Paint()
    private val cellW = paint.measureText("W")
    private val cellH = paint.fontSpacing
    private var snapshot: TermSnapshot? = null
    private var scrollRemainder = 0f

    private val gestures = GestureDetector(context, object : GestureDetector.SimpleOnGestureListener() {
        override fun onSingleTapUp(e: MotionEvent): Boolean { showKeyboard(); return true }
        override fun onScroll(e1: MotionEvent?, e2: MotionEvent, dx: Float, dy: Float): Boolean {
            val total = -dy + scrollRemainder
            val lines = (total / cellH).toInt()
            scrollRemainder = total - lines * cellH
            if (lines != 0) controller.scroll(lines)
            return true
        }
    })

    init {
        isFocusable = true
        isFocusableInTouchMode = true
        setBackgroundColor(BACKGROUND)
    }

    fun refresh() {
        snapshot = controller.terminal?.snapshot()
        contentDescription = controller.terminal?.text()?.joinToString("\n")
        invalidate()
    }

    fun showKeyboard() {
        requestFocus()
        context.getSystemService(InputMethodManager::class.java).showSoftInput(this, InputMethodManager.SHOW_IMPLICIT)
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        controller.resize((w / cellW).toInt().coerceIn(1, 500), (h / cellH).toInt().coerceIn(1, 300))
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent) = gestures.onTouchEvent(event) || super.onTouchEvent(event)

    override fun onDraw(canvas: Canvas) {
        val snap = snapshot ?: return
        val ascent = -paint.ascent()
        snap.rows.forEachIndexed { r, row ->
            val y = r * cellH
            for (run in row.runs) {
                val x = run.col.toInt() * cellW
                val bg = run.bg.argb()
                if (bg != BACKGROUND) {
                    fill.color = bg
                    canvas.drawRect(x, y, x + run.text.length * cellW, y + cellH, fill)
                }
                val p = if (run.bold) bold else paint
                p.color = run.fg.argb()
                p.alpha = if (run.dim) 150 else 255
                p.isUnderlineText = run.underline
                p.isStrikeThruText = run.strike
                p.textSkewX = if (run.italic) -0.2f else 0f
                canvas.drawText(run.text, x, y + ascent, p)
            }
        }
        // mosh local echo: predicted characters, underlined until the server confirms them.
        for (p in snap.predictions) {
            val x = p.col.toInt() * cellW
            val y = p.row.toInt() * cellH
            fill.color = BACKGROUND
            canvas.drawRect(x, y, x + cellW, y + cellH, fill)
            paint.color = Color.WHITE; paint.alpha = 255; paint.isUnderlineText = true
            paint.isStrikeThruText = false; paint.textSkewX = 0f
            canvas.drawText(p.text, x, y + ascent, paint)
        }
        if (snap.cursorVisible) {
            fill.color = Color.argb(if (hasFocus()) 180 else 80, 0xF2, 0x8C, 0xBF)
            val x = snap.cursorCol.toInt() * cellW
            val y = snap.cursorRow.toInt() * cellH
            canvas.drawRect(x, y, x + cellW, y + cellH, fill)
        }
    }

    // ---- keyboard

    override fun onCheckIsTextEditor() = true

    override fun onCreateInputConnection(outAttrs: EditorInfo): InputConnection {
        outAttrs.inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS or
            InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
        outAttrs.imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI or EditorInfo.IME_FLAG_NO_FULLSCREEN
        return object : BaseInputConnection(this, false) {
            override fun commitText(text: CharSequence, newCursorPosition: Int): Boolean {
                val t = text.toString()
                // One keystroke types; anything bigger (keyboard clipboard paste, swipe/voice
                // input) goes through paste, which strips ESC and brackets it when asked to.
                if (t.length <= 1 || (t.length == 2 && Character.isSurrogatePair(t[0], t[1]))) controller.type(t)
                else controller.paste(t)
                return true
            }
            override fun deleteSurroundingText(before: Int, after: Int): Boolean {
                repeat(before.coerceAtLeast(1)) { controller.key(TermKey.Backspace) }; return true
            }
            override fun sendKeyEvent(event: KeyEvent): Boolean {
                if (event.action == KeyEvent.ACTION_DOWN) onKeyDown(event.keyCode, event)
                return true
            }
        }
    }

    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean {
        val mods = KeyMods(event.isCtrlPressed, event.isAltPressed, event.isShiftPressed)
        val special = when (keyCode) {
            KeyEvent.KEYCODE_ENTER -> TermKey.Enter
            KeyEvent.KEYCODE_DEL -> TermKey.Backspace
            KeyEvent.KEYCODE_FORWARD_DEL -> TermKey.Delete
            KeyEvent.KEYCODE_TAB -> TermKey.Tab
            KeyEvent.KEYCODE_ESCAPE -> TermKey.Escape
            KeyEvent.KEYCODE_DPAD_UP -> TermKey.Up
            KeyEvent.KEYCODE_DPAD_DOWN -> TermKey.Down
            KeyEvent.KEYCODE_DPAD_LEFT -> TermKey.Left
            KeyEvent.KEYCODE_DPAD_RIGHT -> TermKey.Right
            KeyEvent.KEYCODE_MOVE_HOME -> TermKey.Home
            KeyEvent.KEYCODE_MOVE_END -> TermKey.End
            KeyEvent.KEYCODE_PAGE_UP -> TermKey.PageUp
            KeyEvent.KEYCODE_PAGE_DOWN -> TermKey.PageDown
            else -> null
        }
        if (special != null) {
            val hasMods = mods.ctrl || mods.alt || mods.shift
            controller.key(special, if (hasMods) mods else null); return true
        }
        val ch = event.getUnicodeChar(0)
        if ((mods.ctrl || mods.alt) && ch != 0) {
            controller.key(TermKey.Char(ch.toChar().toString()), mods); return true
        }
        val typed = event.unicodeChar
        if (typed != 0) { controller.type(typed.toChar().toString()); return true }
        return super.onKeyDown(keyCode, event)
    }
}

private fun Rgb.argb() = Color.rgb(r.toInt(), g.toInt(), b.toInt())
