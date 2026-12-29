package dev.orbita.toolbar;

import android.app.Fragment;
import android.os.Bundle;
import android.view.LayoutInflater;
import android.view.Menu;
import android.view.MenuInflater;
import android.view.MenuItem;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;

@SuppressWarnings("deprecation")
public final class ReaderFragment extends Fragment {
    public Button label;
    public MenuItem extra;

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        setHasOptionsMenu(true);
    }

    @Override public View onCreateView(LayoutInflater inflater, ViewGroup host, Bundle state) {
        View root = inflater.inflate(R.layout.page, host, false);
        label = (Button) root.findViewById(R.id.label);
        return root;
    }

    @Override public void onCreateOptionsMenu(Menu menu, MenuInflater inflater) {
        super.onCreateOptionsMenu(menu, inflater);
        inflater.inflate(R.menu.actions, menu);
        extra = menu.findItem(R.id.page_masked);
        extra.setVisible(false);
    }

    @Override public boolean onOptionsItemSelected(MenuItem item) {
        int id = item.getItemId();
        if (id == R.id.page_apply) {
            label.setText("Applied");
            extra.setVisible(true);
            return true;
        }
        if (id == R.id.page_masked) {
            label.setText("Extra selected");
            extra.setVisible(false);
            return true;
        }
        if (id == R.id.page_reset) {
            label.setText("Reset");
            return true;
        }
        return false;
    }
}
