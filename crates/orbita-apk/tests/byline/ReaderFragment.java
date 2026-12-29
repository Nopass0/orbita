package dev.orbita.byline;

import actions.Open;
import android.app.Fragment;
import android.content.ContentResolver;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.view.LayoutInflater;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.TextView;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;

import static android.app.Activity.RESULT_OK;

@SuppressWarnings("deprecation")
public final class ReaderFragment extends Fragment {
    private Button label;
    private TextView text;

    @Override public View onCreateView(LayoutInflater inflater, ViewGroup host, Bundle state) {
        View root = inflater.inflate(R.layout.page, host, false);
        label = (Button) root.findViewById(R.id.label);
        label.setOnClickListener(new Open(this));
        text = (TextView) root.findViewById(R.id.text);
        return root;
    }

    @Override public void onActivityResult(int code, int result, Intent data) {
        if (code != 1 || result != RESULT_OK || data == null) {
            label.setText("Cancelled");
            text.setText("");
            return;
        }
        Uri selected = data.getData();
        ContentResolver resolver = getActivity().getContentResolver();
        String name = FileName.read(selected, resolver);
        if (name == null) {
            return;
        }
        try {
            InputStream input = resolver.openInputStream(selected);
            byte[] buffer = new byte[8];
            ByteArrayOutputStream output = new ByteArrayOutputStream();
            int count;
            while ((count = input.read(buffer)) != -1) {
                output.write(buffer, 0, count);
            }
            input.close();
            label.setText(name);
            text.setText(new String(output.toByteArray(), StandardCharsets.UTF_8));
        } catch (IOException failure) {
            return;
        }
    }
}
