# Runewatt UI conventions

Use continuous scrolling for long lists. Do not add page-number navigation, previous/next
pages, or manual Load more buttons. Fetch additional server results automatically using
stable cursors. Preserve existing rows and scroll position, reset cursors on filter changes,
and guard against concurrent requests, duplicate results, and automatic retry loops.

When the complete list is already local, lay out all compact rows immediately (or virtualize
with the full reserved extent). Do not grow its scroll height in batches. Known-size lists
should have a stable scrollbar; load heavy row details only when opened.
