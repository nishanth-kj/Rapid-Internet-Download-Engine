package com.nishanth_kj.ride;

import android.content.Context;
import android.view.LayoutInflater;
import android.view.View;
import android.view.ViewGroup;
import android.widget.CheckBox;
import android.widget.ImageButton;
import android.widget.ImageView;
import android.widget.TextView;
import androidx.annotation.NonNull;
import androidx.recyclerview.widget.RecyclerView;
import com.google.android.material.progressindicator.LinearProgressIndicator;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.Set;
import java.util.List;
import java.util.Locale;



public class DownloadAdapter extends RecyclerView.Adapter<DownloadAdapter.ViewHolder> {

    public interface OnDownloadActionListener {
        void onPause(DownloadItem item);
        void onResume(DownloadItem item);
        void onCancel(DownloadItem item);
        void onOpen(DownloadItem item);
        void onRowMenu(View anchor, DownloadItem item);
        /** Multi-select: how many rows are ticked (0 = selection ended). */
        void onSelectionChanged(int count);
    }

    private List<DownloadItem> items = new ArrayList<>();
    private final OnDownloadActionListener listener;
    private int selectedId = -1;
    /** True until the user closes the selection bar, even if every tick is cleared. */
    private boolean selecting;
    /** Rows ticked in multi-select mode (by stable key). */
    private final Set<Long> checked = new HashSet<>();

    public DownloadAdapter(OnDownloadActionListener listener) {
        this.listener = listener;
        // Stable ids let the list update in place instead of redrawing (and blinking) every row.
        setHasStableIds(true);
    }

    /** A download's identity across refreshes: its address, plus torrent vs. HTTP. */
    static long keyOf(DownloadItem item) {
        // Address + engine id: unique even if the same link is in the list twice.
        long h = item.url == null ? 0 : item.url.hashCode() & 0xffffffffL;
        return ((h << 21) ^ (item.id & 0xfffffL)) << 1 | (item.isTorrent ? 1 : 0);
    }

    @Override
    public long getItemId(int position) {
        return keyOf(items.get(position));
    }

    public boolean isSelecting() {
        return selecting;
    }

    public void selectAll() {
        selecting = true;
        for (DownloadItem item : items) checked.add(keyOf(item));
        notifyDataSetChanged();
        listener.onSelectionChanged(checked.size());
    }

    public void beginSelection(DownloadItem item) {
        selecting = true;
        if (item != null) checked.add(keyOf(item));
        notifyDataSetChanged();
        listener.onSelectionChanged(checked.size());
    }

    public void clearSelection() {
        if (!selecting && checked.isEmpty()) return;
        selecting = false;
        checked.clear();
        notifyDataSetChanged();
        listener.onSelectionChanged(0);
    }

    /** The ticked downloads that are still in the list. */
    public List<DownloadItem> checkedItems() {
        List<DownloadItem> out = new ArrayList<>();
        for (DownloadItem item : items) if (checked.contains(keyOf(item))) out.add(item);
        return out;
    }

    private void toggle(DownloadItem item) {
        selecting = true;
        long k = keyOf(item);
        if (!checked.remove(k)) checked.add(k);
        notifyDataSetChanged();
        listener.onSelectionChanged(checked.size());
    }

    public void updateList(List<DownloadItem> newItems) {
        boolean sameOrder = items.size() == newItems.size();
        if (sameOrder) {
            for (int i = 0; i < items.size(); i++) {
                if (keyOf(items.get(i)) != keyOf(newItems.get(i))) {
                    sameOrder = false;
                    break;
                }
            }
        }
        this.items = newItems;
        // Ticks for downloads that left the list go away.
        Set<Long> present = new HashSet<>();
        for (DownloadItem item : newItems) present.add(keyOf(item));
        if (checked.retainAll(present) && selecting) listener.onSelectionChanged(checked.size());
        boolean stillSelected = false;
        for (DownloadItem item : items) {
            if (item.id == selectedId) {
                stillSelected = true;
                break;
            }
        }
        if (!stillSelected && !items.isEmpty()) {
            selectedId = items.get(0).id;
        } else if (items.isEmpty()) {
            selectedId = -1;
        }
        if (sameOrder && !items.isEmpty()) {
            notifyItemRangeChanged(0, items.size(), "progress");
        } else {
            notifyDataSetChanged();
        }
    }

    public DownloadItem getSelectedItem() {
        for (DownloadItem item : items) {
            if (item.id == selectedId) return item;
        }
        return null;
    }

    @NonNull
    @Override
    public ViewHolder onCreateViewHolder(@NonNull ViewGroup parent, int viewType) {
        View view = LayoutInflater.from(parent.getContext()).inflate(R.layout.item_download, parent, false);
        return new ViewHolder(view);
    }

    @Override
    public void onBindViewHolder(@NonNull ViewHolder holder, int position) {
        bindRow(holder, items.get(position));
        holder.itemView.setOnClickListener(v -> {
            DownloadItem current = itemAt(holder);
            if (current == null) return;
            if (isSelecting()) {
                toggle(current);
                return;
            }
            selectedId = current.id;
            notifyDataSetChanged();
        });
        holder.itemView.setOnLongClickListener(v -> {
            DownloadItem current = itemAt(holder);
            if (current == null) return true;
            toggle(current);
            return true;
        });
        holder.btnPauseResume.setOnClickListener(v -> {
            DownloadItem current = itemAt(holder);
            if (current == null) return;
            selectedId = current.id;
            if (current.status == 1) listener.onPause(current);
            else if (current.status == 3) listener.onOpen(current);
            else listener.onResume(current);
        });
        holder.btnRowMore.setOnClickListener(v -> {
            DownloadItem current = itemAt(holder);
            if (current == null) return;
            selectedId = current.id;
            notifyDataSetChanged();
            listener.onRowMenu(v, current);
        });
    }

    @Override
    public void onBindViewHolder(@NonNull ViewHolder holder, int position, @NonNull List<Object> payloads) {
        if (payloads.isEmpty()) {
            onBindViewHolder(holder, position);
            return;
        }
        // Progress-only refresh must not reset click listeners: that cancels a long-press.
        bindRow(holder, items.get(position));
    }

    private DownloadItem itemAt(ViewHolder holder) {
        int pos = holder.getAdapterPosition();
        if (pos == RecyclerView.NO_POSITION || pos >= items.size()) return null;
        return items.get(pos);
    }

    private void bindRow(ViewHolder holder, DownloadItem item) {
        Context ctx = holder.itemView.getContext();
        holder.tvFilename.setText(item.filename);
        holder.tvTag.setText(item.isTorrent
                ? ("Torrent · " + item.seeds + " seeds")
                : (item.threads + (item.threads == 1 ? " connection" : " connections")));
        holder.progressBar.setProgress(item.getProgressPercent());
        holder.tvProgress.setText(item.getFormattedDownloaded() + " / " + item.getFormattedTotal()
                + " (" + item.getProgressPercent() + "%)");
        bindCategoryIcon(holder.ivFileIcon, item);

        int accentColor = ctx.getColor(R.color.idm_accent);
        int successColor = ctx.getColor(R.color.idm_success);
        int dangerColor = ctx.getColor(R.color.classic_danger);
        int mutedColor = ctx.getColor(R.color.classic_muted);

        if (item.status == 1) {
            holder.tvSpeed.setText(item.getFormattedSpeed());
            holder.tvSpeed.setTextColor(accentColor);
            holder.progressBar.setIndicatorColor(accentColor);
            holder.btnPauseResume.setImageResource(R.drawable.ic_pause);
            holder.btnPauseResume.setColorFilter(accentColor);
            holder.btnPauseResume.setContentDescription("Pause");
        } else if (item.status == 2) {
            holder.tvSpeed.setText("Paused");
            holder.tvSpeed.setTextColor(mutedColor);
            holder.progressBar.setIndicatorColor(mutedColor);
            holder.btnPauseResume.setImageResource(R.drawable.ic_play);
            holder.btnPauseResume.setColorFilter(accentColor);
            holder.btnPauseResume.setContentDescription("Resume");
        } else if (item.status == 3) {
            holder.tvSpeed.setText("Completed");
            holder.tvSpeed.setTextColor(successColor);
            holder.progressBar.setIndicatorColor(successColor);
            holder.btnPauseResume.setImageResource(R.drawable.ic_open_in_new);
            holder.btnPauseResume.setColorFilter(successColor);
            holder.btnPauseResume.setContentDescription("Open");
        } else if (item.status == 4) {
            holder.tvSpeed.setText(item.error != null ? item.error : "Error");
            holder.tvSpeed.setTextColor(dangerColor);
            holder.progressBar.setIndicatorColor(dangerColor);
            holder.btnPauseResume.setImageResource(R.drawable.ic_play);
            holder.btnPauseResume.setColorFilter(dangerColor);
            holder.btnPauseResume.setContentDescription("Retry");
        } else {
            holder.tvSpeed.setText("Queued");
            holder.tvSpeed.setTextColor(mutedColor);
            holder.progressBar.setIndicatorColor(accentColor);
            holder.btnPauseResume.setImageResource(R.drawable.ic_play);
            holder.btnPauseResume.setColorFilter(accentColor);
            holder.btnPauseResume.setContentDescription("Start");
        }

        boolean ticked = checked.contains(keyOf(item));
        holder.cbSelect.setVisibility(selecting ? View.VISIBLE : View.GONE);
        holder.cbSelect.setChecked(ticked);
        holder.iconContainer.setVisibility(selecting ? View.GONE : View.VISIBLE);
        int actionVis = selecting ? View.GONE : View.VISIBLE;
        holder.btnPauseResume.setVisibility(actionVis);
        holder.btnRowMore.setVisibility(actionVis);
        holder.itemView.setBackgroundColor(ctx.getColor(
                ticked || (!selecting && item.id == selectedId) ? R.color.classic_selected : R.color.classic_row));
        holder.itemView.setActivated(ticked);
    }

    private void bindCategoryIcon(ImageView iv, DownloadItem item) {
        if (item.isTorrent) {
            iv.setImageResource(R.drawable.ic_torrent);
            return;
        }
        String fname = item.filename == null ? "" : item.filename.toLowerCase(Locale.US);
        if (fname.endsWith(".mp4") || fname.endsWith(".mkv") || fname.endsWith(".avi")
                || fname.endsWith(".webm") || fname.endsWith(".mov") || fname.endsWith(".ts")) {
            iv.setImageResource(R.drawable.ic_video);
        } else if (fname.endsWith(".mp3") || fname.endsWith(".flac") || fname.endsWith(".aac")
                || fname.endsWith(".ogg") || fname.endsWith(".wav") || fname.endsWith(".m4a")) {
            iv.setImageResource(R.drawable.ic_music);
        } else if (fname.endsWith(".jpg") || fname.endsWith(".jpeg") || fname.endsWith(".png")
                || fname.endsWith(".webp") || fname.endsWith(".gif")) {
            iv.setImageResource(R.drawable.ic_image);
        } else if (fname.endsWith(".zip") || fname.endsWith(".rar") || fname.endsWith(".7z")
                || fname.endsWith(".tar") || fname.endsWith(".gz")) {
            iv.setImageResource(R.drawable.ic_archive);
        } else if (fname.endsWith(".apk") || fname.endsWith(".exe") || fname.endsWith(".msi")
                || fname.endsWith(".iso")) {
            iv.setImageResource(R.drawable.ic_apps);
        } else if (fname.endsWith(".pdf") || fname.endsWith(".doc") || fname.endsWith(".docx")
                || fname.endsWith(".txt") || fname.endsWith(".epub")) {
            iv.setImageResource(R.drawable.ic_doc);
        } else {
            iv.setImageResource(R.drawable.ic_download);
        }
    }

    @Override
    public int getItemCount() {
        return items.size();
    }

    public static class ViewHolder extends RecyclerView.ViewHolder {
        ImageView ivFileIcon;
        TextView tvFilename, tvTag, tvProgress, tvSpeed;
        LinearProgressIndicator progressBar;
        ImageButton btnPauseResume, btnRowMore;
        CheckBox cbSelect;
        View iconContainer;

        public ViewHolder(@NonNull View itemView) {
            super(itemView);
            ivFileIcon = itemView.findViewById(R.id.ivFileIcon);
            tvFilename = itemView.findViewById(R.id.tvFilename);
            tvTag = itemView.findViewById(R.id.tvTag);
            tvProgress = itemView.findViewById(R.id.tvProgress);
            tvSpeed = itemView.findViewById(R.id.tvSpeed);
            progressBar = itemView.findViewById(R.id.progressBar);
            btnPauseResume = itemView.findViewById(R.id.btnPauseResume);
            btnRowMore = itemView.findViewById(R.id.btnRowMore);
            cbSelect = itemView.findViewById(R.id.cbSelect);
            iconContainer = itemView.findViewById(R.id.iconContainer);
        }
    }

    /** The rows as shown, in order. */
    public List<DownloadItem> getItems() {
        return new ArrayList<>(items);
    }
}
