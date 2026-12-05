package dev.donut

import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** A text button in a top bar: shown in the bar while it fits, in the overflow menu once it doesn't. */
class BarAction(val label: String, val tag: String? = null, val enabled: Boolean = true, val onClick: () -> Unit)

/**
 * A TopAppBar whose actions never draw over its navigation button or its title. Material's bar
 * measures the navigation and the actions at full width and lets them overlap when the two don't
 * fit (a chat in a 7" tablet's narrow pane drew Back over Changes). This one measures each label
 * as the bar will draw it (the font scale included) and moves the actions that would leave the
 * title less than [minTitle] into a ⋮ menu, last first. The title is one line, ellipsized.
 * Menu items keep the action's test tag; the ⋮ button is tagged [overflowTag].
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AdaptiveTopBar(
    title: String,
    navigation: BarAction?,
    actions: List<BarAction>,
    modifier: Modifier = Modifier,
    overflowTag: String = "bar.more",
    minTitle: Dp = 64.dp,
) {
    BoxWithConstraints(modifier) {
        val measurer = rememberTextMeasurer()
        val style = MaterialTheme.typography.labelLarge
        val density = LocalDensity.current
        // A TextButton: 12 dp of padding either side of its label, at least 58 dp wide.
        fun width(a: BarAction): Dp = with(density) { measurer.measure(a.label, style, maxLines = 1).size.width.toDp() }
            .plus(24.dp).coerceAtLeast(ButtonDefaults.MinWidth)
        val shownCount = remember(actions.map { it.label }, maxWidth, density, style) {
            // The bar's own 4 dp padding either side, the title's 16 dp start inset, and the title.
            val budget = maxWidth - 8.dp - 16.dp - minTitle - (navigation?.let { width(it) } ?: 0.dp)
            val widths = actions.map(::width)
            if (widths.fold(0.dp) { s, w -> s + w } <= budget) actions.size
            else {
                // Room for the ⋮ button first, then as many actions as fit beside it.
                var left = budget - 48.dp
                widths.takeWhile { w -> (left - w >= 0.dp).also { if (it) left -= w } }.size
            }
        }
        val shown = actions.take(shownCount)
        val overflow = actions.drop(shownCount)
        var menu by remember { mutableStateOf(false) }
        TopAppBar(
            title = { Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis) },
            navigationIcon = {
                navigation?.let { n ->
                    TextButton(onClick = n.onClick, enabled = n.enabled,
                        modifier = n.tag?.let { Modifier.testTag(it) } ?: Modifier) { Text(n.label, maxLines = 1) }
                }
            },
            actions = {
                shown.forEach { a ->
                    TextButton(onClick = a.onClick, enabled = a.enabled,
                        modifier = a.tag?.let { Modifier.testTag(it) } ?: Modifier) { Text(a.label, maxLines = 1) }
                }
                if (overflow.isNotEmpty()) {
                    IconButton(onClick = { menu = true }, Modifier.testTag(overflowTag)) { Icon(Icons.Default.MoreVert, "More") }
                    DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                        overflow.forEach { a ->
                            DropdownMenuItem(text = { Text(a.label) }, enabled = a.enabled,
                                onClick = { menu = false; a.onClick() },
                                modifier = a.tag?.let { Modifier.testTag(it) } ?: Modifier)
                        }
                    }
                }
            },
        )
    }
}
