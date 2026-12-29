package dev.orbita.args;

import android.app.Activity;
import android.app.Fragment;
import android.os.Bundle;
import android.view.LayoutInflater;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;

@SuppressWarnings("deprecation")
public final class ReaderFragment extends Fragment {
    @Override public void onAttach(Activity activity) {
        super.onAttach(activity);
    }

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
    }

    @Override public View onCreateView(LayoutInflater inflater, ViewGroup host, Bundle state) {
        return inflater.inflate(R.layout.page, host, false);
    }

    @Override public void onViewCreated(View root, Bundle state) {
        super.onViewCreated(root, state);
        Button label = (Button) root.findViewById(R.id.label);
        label.setText(getArguments().getString("caption"));
    }

    @Override public void onResume() {
        super.onResume();
    }
}
