package com.nishanth_kj.ride;

import android.app.Dialog;
import android.graphics.drawable.ColorDrawable;
import android.os.Handler;
import android.os.Looper;
import android.view.LayoutInflater;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowManager;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.PopupMenu;
import android.widget.TextView;
import android.widget.Toast;
import androidx.recyclerview.widget.LinearLayoutManager;
import androidx.recyclerview.widget.RecyclerView;
import com.google.android.material.chip.Chip;
import com.google.android.material.chip.ChipGroup;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

/** The Link Grabber window: paste links or a page, see what was found as it arrives, pick, download. */
final class LinkGrabberDialog {
    /** What fills the list; runs off the main thread. */
    interface Search {
        void run(PageGrabber grabber);
    }

    private final MainActivity activity;
    private final Dialog dialog;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final List<PageGrabber.Row> all = Collections.synchronizedList(new ArrayList<>());
    private final List<PageGrabber> searches = new ArrayList<>();
    private final Adapter adapter = new Adapter();
    private final String userAgent;
    private final boolean mediaOnly;
    private int running;
    private int sort;
    private boolean refreshQueued;

    private final TextView count;
    private final TextView empty;
    private final RecyclerView list;
    private final CheckBox selectAll;
    private final ChipGroup types;

    LinkGrabberDialog(MainActivity activity, String userAgent, boolean mediaOnly) {
        this.activity = activity;
        this.userAgent = userAgent;
        this.mediaOnly = mediaOnly;
        dialog = new Dialog(activity, R.style.Theme_Ride_GrabberDialog);
        dialog.setContentView(R.layout.dialog_grabber);
        Window window = dialog.getWindow();
        if (window != null) {
            window.setLayout(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT);
            window.setBackgroundDrawable(new ColorDrawable(activity.getColor(R.color.classic_panel)));
            window.addFlags(WindowManager.LayoutParams.FLAG_DRAWS_SYSTEM_BAR_BACKGROUNDS);
            window.setStatusBarColor(activity.getColor(R.color.classic_blue));
        }
        count = dialog.findViewById(R.id.tvGrabberCount);
        empty = dialog.findViewById(R.id.tvGrabberEmpty);
        list = dialog.findViewById(R.id.rvGrabberLinks);
        selectAll = dialog.findViewById(R.id.cbGrabberSelectAll);
        types = dialog.findViewById(R.id.grabberTypes);
        ((TextView) dialog.findViewById(R.id.tvGrabberTitle)).setText(mediaOnly ? "Media" : "Link Grabber");
        list.setLayoutManager(new LinearLayoutManager(activity));
        list.setAdapter(adapter);

        if (mediaOnly) {
            for (int i = 0; i < types.getChildCount(); i++) {
                View chip = types.getChildAt(i);
                Object tag = chip.getTag();
                if (!"video".equals(tag) && !"audio".equals(tag) && !"image".equals(tag) && !"subtitle".equals(tag)) chip.setVisibility(View.GONE);
            }
        }
        for (int i = 0; i < types.getChildCount(); i++) {
            ((Chip) types.getChildAt(i)).setOnCheckedChangeListener((b, on) -> refresh());
        }

        EditText input = dialog.findViewById(R.id.etGrabberInput);
        dialog.findViewById(R.id.grabberInputRow).setVisibility(mediaOnly ? View.GONE : View.VISIBLE);
        dialog.findViewById(R.id.btnGrabberFind).setOnClickListener(v -> {
            List<String> links = MainActivity.allLinks(input.getText().toString());
            if (links.isEmpty()) {
                String typed = input.getText().toString().trim();
                // "example.com/page" typed without https://
                if (typed.contains(".") && !typed.contains(" ")) links = Collections.singletonList("https://" + typed);
            }
            if (links.isEmpty()) {
                Toast.makeText(activity, "No link found", Toast.LENGTH_SHORT).show();
                return;
            }
            input.setText("");
            input.clearFocus();
            addLinks(links);
        });
        dialog.findViewById(R.id.btnGrabberSort).setOnClickListener(this::showSort);
        dialog.findViewById(R.id.btnGrabberClose).setOnClickListener(v -> dialog.dismiss());
        dialog.findViewById(R.id.btnGrabberCancel).setOnClickListener(v -> dialog.dismiss());
        View fromFile = dialog.findViewById(R.id.btnGrabberFromFile);
        fromFile.setVisibility(mediaOnly ? View.GONE : View.VISIBLE);
        fromFile.setOnClickListener(v -> {
            dialog.dismiss();
            activity.pickLinksFile();
        });
        dialog.findViewById(R.id.btnGrabberDownload).setOnClickListener(v -> download());
        dialog.setOnDismissListener(d -> {
            for (PageGrabber g : searches) g.stop();
        });
    }

    void show() {
        refresh();
        dialog.show();
    }

    void addLinks(List<String> links) {
        search(g -> g.addLinks(links));
    }

    void search(Search what) {
        PageGrabber g = new PageGrabber(userAgent, row -> {
            synchronized (all) {
                for (PageGrabber.Row r : all) if (r.url.equals(row.url)) return;
                all.add(row);
            }
            queueRefresh();
        }, this::queueRefresh);
        searches.add(g);
        running++;
        refresh();
        new Thread(() -> {
            try {
                what.run(g);
                g.finish();
            } catch (InterruptedException ignored) {
                // closed
            } finally {
                main.post(() -> {
                    running--;
                    refresh();
                });
            }
        }, "link-grabber").start();
    }

    /** Many rows arrive at once; the list is redrawn at most five times a second. */
    private void queueRefresh() {
        main.post(() -> {
            if (refreshQueued) return;
            refreshQueued = true;
            main.postDelayed(() -> {
                refreshQueued = false;
                refresh();
            }, 200);
        });
    }

    private void refresh() {
        Chip allChip = dialog.findViewById(R.id.chipGrabAll);
        boolean everything = !mediaOnly && allChip.isChecked();
        Set<String> on = new HashSet<>();
        for (int i = 0; i < types.getChildCount(); i++) {
            Chip chip = (Chip) types.getChildAt(i);
            if (chip.isChecked() && chip.getVisibility() == View.VISIBLE && chip.getTag() != null) on.add(chip.getTag().toString());
        }
        List<PageGrabber.Row> visible = new ArrayList<>();
        int hidden = 0;
        synchronized (all) {
            for (PageGrabber.Row r : all) {
                // "other" has no button of its own, so it is always listed.
                if (everything || on.contains(r.type) || (!mediaOnly && r.type.equals("other"))) visible.add(r);
                else hidden++;
            }
        }
        Collections.sort(visible, this::compare);
        adapter.items = visible;
        adapter.notifyDataSetChanged();
        boolean none = visible.isEmpty();
        empty.setVisibility(none ? View.VISIBLE : View.GONE);
        list.setVisibility(none ? View.INVISIBLE : View.VISIBLE);
        if (hidden > 0) empty.setText(hidden + " found, hidden by the file types above");
        else if (running > 0) empty.setText("Searching…");
        else if (mediaOnly) empty.setText("No media found. Start the video first, then try again.");
        else empty.setText("Paste links, a web page address or any text with links above, then tap Find.");
        updateCount();
    }

    private void updateCount() {
        int checked = 0;
        for (PageGrabber.Row r : adapter.items) if (r.checked) checked++;
        count.setText((running > 0 ? "Searching… " : "") + checked + " / " + adapter.items.size());
        selectAll.setOnCheckedChangeListener(null);
        selectAll.setChecked(!adapter.items.isEmpty() && checked == adapter.items.size());
        selectAll.setOnCheckedChangeListener((b, on) -> {
            for (PageGrabber.Row r : adapter.items) r.checked = on;
            adapter.notifyDataSetChanged();
            updateCount();
        });
    }

    private void showSort(View anchor) {
        PopupMenu popup = new PopupMenu(activity, anchor);
        String[] names = {"As found", "Biggest first", "Smallest first", "Name A–Z", "Name Z–A", "File type"};
        for (int i = 0; i < names.length; i++) popup.getMenu().add(0, i, i, names[i]);
        popup.getMenu().setGroupCheckable(0, true, true);
        popup.getMenu().findItem(sort).setChecked(true);
        popup.setOnMenuItemClickListener(item -> {
            sort = item.getItemId();
            refresh();
            return true;
        });
        popup.show();
    }

    private int compare(PageGrabber.Row a, PageGrabber.Row b) {
        int c = 0;
        switch (sort) {
            case 1: c = Long.compare(b.size, a.size); break;
            case 2: c = Long.compare(a.size, b.size); break;
            case 3: c = a.name.compareToIgnoreCase(b.name); break;
            case 4: c = b.name.compareToIgnoreCase(a.name); break;
            case 5: c = a.type.compareTo(b.type); break;
            default: break;
        }
        return c;
    }

    private void download() {
        int n = 0;
        for (PageGrabber.Row r : adapter.items) {
            if (!r.checked) continue;
            activity.startGrabbed(r);
            n++;
        }
        if (n == 0) {
            Toast.makeText(activity, "Nothing is ticked", Toast.LENGTH_SHORT).show();
            return;
        }
        dialog.dismiss();
        Toast.makeText(activity, n + (n == 1 ? " download added" : " downloads added"), Toast.LENGTH_SHORT).show();
    }

    private final class Adapter extends RecyclerView.Adapter<Holder> {
        List<PageGrabber.Row> items = new ArrayList<>();

        @Override
        public Holder onCreateViewHolder(ViewGroup parent, int viewType) {
            return new Holder(LayoutInflater.from(parent.getContext()).inflate(R.layout.item_grabber_link, parent, false));
        }

        @Override
        public void onBindViewHolder(Holder h, int position) {
            PageGrabber.Row r = items.get(position);
            h.name.setText(r.name);
            String size = r.size > 0 ? DownloadItem.formatBytes(r.size) + " · " : "";
            h.meta.setText((r.error != null ? r.error + " · " : r.type + " · " + size) + r.url);
            h.box.setOnCheckedChangeListener(null);
            h.box.setChecked(r.checked);
            h.box.setOnCheckedChangeListener((b, on) -> {
                r.checked = on;
                updateCount();
            });
            h.itemView.setOnClickListener(v -> h.box.toggle());
        }

        @Override
        public int getItemCount() {
            return items.size();
        }
    }

    private static final class Holder extends RecyclerView.ViewHolder {
        final CheckBox box;
        final TextView name;
        final TextView meta;

        Holder(View v) {
            super(v);
            box = v.findViewById(R.id.cbGrabberItem);
            name = v.findViewById(R.id.tvGrabberName);
            meta = v.findViewById(R.id.tvGrabberMeta);
        }
    }
}
