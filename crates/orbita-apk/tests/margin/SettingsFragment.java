package dev.orbita.margin;

import android.os.Bundle;
import android.preference.PreferenceFragment;
import android.util.TypedValue;
import android.view.View;

@SuppressWarnings("deprecation")
public final class SettingsFragment extends PreferenceFragment {
    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        addPreferencesFromResource(R.xml.settings);
    }

    @Override public void onViewCreated(View root, Bundle state) {
        super.onViewCreated(root, state);
        TypedValue value = new TypedValue();
        if (getActivity().getTheme().resolveAttribute(android.R.attr.actionBarSize, value, true)) {
            int height = getResources().getDimensionPixelSize(value.resourceId);
            root.setPadding(0, height, 0, 0);
        }
    }

    @Override public void onResume() {
        super.onResume();
        getActivity().setTitle("Reading preferences");
    }
}
