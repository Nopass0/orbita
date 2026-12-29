package dev.orbita.fields;

import android.app.Activity;
import android.app.Fragment;
import android.os.Bundle;
import android.view.LayoutInflater;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;

@SuppressWarnings("deprecation")
public final class ReaderFragment extends Fragment {
    public String title = "Stored field";
    public Button label;
    public View page;

    @Override public void onAttach(Activity activity) {
        super.onAttach(activity);
    }

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
    }

    @Override public View onCreateView(LayoutInflater inflater, ViewGroup host, Bundle state) {
        View root = inflater.inflate(R.layout.page, host, false);
        label = (Button) root.findViewById(R.id.label);
        page = root;
        return page;
    }

    @Override public void onViewCreated(View root, Bundle state) {
        super.onViewCreated(root, state);
        label.setText(title);
    }

    @Override public void onResume() {
        super.onResume();
    }
}
