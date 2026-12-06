package com.lifetracker.feature.notes

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.StickyNote2
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.lifetracker.core.designsystem.AppDimens
import com.lifetracker.core.designsystem.LocalAppColors
import com.lifetracker.core.i18n.I18n
import com.lifetracker.core.network.model.StickyNoteResponse

/**
 * Sticky-notes tab: two-column card grid (RN `app/(app)/sticky-notes.tsx`),
 * optimistic create/edit/delete handled by the ViewModel. Empty and loading
 * states mirror the notes tab.
 */
@Composable
fun StickyNotesTab(
    notes: List<StickyNoteResponse>,
    isLoading: Boolean,
    onOpen: (StickyNoteResponse) -> Unit,
    onDelete: (StickyNoteResponse) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalAppColors.current
    when {
        isLoading -> Box(modifier = modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            CircularProgressIndicator(color = colors.primary)
        }

        notes.isEmpty() -> Box(modifier = modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            Column(
                horizontalAlignment = Alignment.CenterHorizontally,
                modifier = Modifier.padding(AppDimens.SpacingLg),
            ) {
                Icon(
                    imageVector = Icons.Outlined.StickyNote2,
                    contentDescription = null,
                    tint = colors.textMuted,
                    modifier = Modifier.size(40.dp),
                )
                Text(
                    text = I18n.t("stickyNotes.empty"),
                    fontSize = 16.sp,
                    fontWeight = FontWeight.Medium,
                    color = colors.foreground,
                    modifier = Modifier.padding(top = AppDimens.SpacingMd),
                )
                Text(
                    text = I18n.t("stickyNotes.emptyDescription"),
                    fontSize = 13.sp,
                    color = colors.textMuted,
                    modifier = Modifier.padding(top = AppDimens.SpacingXs),
                )
            }
        }

        else -> LazyVerticalGrid(
            columns = GridCells.Fixed(2),
            modifier = modifier.fillMaxSize(),
            contentPadding = PaddingValues(16.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            items(notes, key = { it.id }) { note ->
                StickyNoteCard(
                    note = note,
                    onOpen = { onOpen(note) },
                    onDelete = { onDelete(note) },
                )
            }
        }
    }
}

@Composable
private fun StickyNoteCard(
    note: StickyNoteResponse,
    onOpen: () -> Unit,
    onDelete: () -> Unit,
) {
    val colors = LocalAppColors.current
    val shape = RoundedCornerShape(AppDimens.RadiusMd)
    val hasTitle = note.title.isNotBlank()
    val hasDescription = note.description.isNotBlank()

    Box(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 132.dp)
            .clip(shape)
            .border(1.dp, colors.border, shape)
            .background(colors.sticky)
            .clickable(onClick = onOpen)
            .padding(14.dp),
    ) {
        Column(modifier = Modifier.fillMaxWidth()) {
            if (hasTitle) {
                Text(
                    text = note.title,
                    fontSize = 14.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = colors.foreground,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            when {
                hasDescription -> Text(
                    text = note.description,
                    fontSize = 13.sp,
                    color = colors.textMuted,
                    maxLines = 4,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(top = AppDimens.SpacingSm),
                )

                // Both blank: nudge with the description placeholder.
                !hasTitle -> Text(
                    text = I18n.t("stickyNotes.descriptionPlaceholder"),
                    fontSize = 13.sp,
                    color = colors.textMuted,
                    maxLines = 4,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(top = AppDimens.SpacingSm),
                )
            }
        }

        // X overlay: its own clickable swallows the tap so it never opens.
        Box(
            modifier = Modifier
                .align(Alignment.TopEnd)
                .size(32.dp)
                .clip(shape)
                .clickable(onClick = onDelete),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = Icons.Outlined.Close,
                contentDescription = I18n.t("stickyNotes.delete"),
                tint = colors.textMuted,
                modifier = Modifier.size(16.dp),
            )
        }
    }
}
