package dev.orbita.caption;

import android.app.Activity;
import android.app.Fragment;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.preference.PreferenceManager;
import android.view.LayoutInflater;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;

@SuppressWarnings("deprecation")
public final class ReaderFragment extends Fragment {
    public final SharedPreferences defaults() {
        return PreferenceManager.getDefaultSharedPreferences(getActivity());
    }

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
        String fallback = getResources().getString(R.string.initial);
        label.setText(defaults().getString("caption", fallback));
    }

    @Override public void onResume() {
        super.onResume();
    }
}
