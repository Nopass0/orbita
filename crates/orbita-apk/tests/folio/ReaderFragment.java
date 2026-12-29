package dev.orbita.folio;

import android.app.Fragment;
import android.content.Intent;
import android.os.Bundle;
import android.view.LayoutInflater;
import android.view.Menu;
import android.view.MenuInflater;
import android.view.MenuItem;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;

import static android.app.Activity.RESULT_OK;

@SuppressWarnings("deprecation")
public final class ReaderFragment extends Fragment {
    private Button label;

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
    }

    @Override public boolean onOptionsItemSelected(MenuItem item) {
        if (item.getItemId() != R.id.open) {
            return false;
        }
        Intent request = new Intent("android.intent.action.OPEN_DOCUMENT");
        request.addCategory(Intent.CATEGORY_OPENABLE);
        request.setType("text/*");
        startActivityForResult(request, 1);
        return true;
    }

    @Override public void onActivityResult(int code, int result, Intent data) {
        if (code != 1 || result != RESULT_OK || data == null) {
            label.setText("Cancelled");
            return;
        }
        try {
            InputStream input = getActivity().getContentResolver().openInputStream(data.getData());
            byte[] buffer = new byte[8];
            ByteArrayOutputStream output = new ByteArrayOutputStream();
            int count;
            while ((count = input.read(buffer)) != -1) {
                output.write(buffer, 0, count);
            }
            input.close();
            label.setText(new String(output.toByteArray(), StandardCharsets.UTF_8));
        } catch (IOException failure) {
            return;
        }
    }
}
