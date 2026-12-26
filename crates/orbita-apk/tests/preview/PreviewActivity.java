package dev.orbita.preview;

import android.app.Activity;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.net.Uri;
import android.os.Bundle;
import android.view.View;
import android.widget.ImageView;
import android.widget.TextView;
import java.io.IOException;
import java.io.InputStream;

/** Two standard ways of displaying the result of a document picker. */
public final class PreviewActivity extends Activity implements View.OnClickListener {
    private TextView status;
    private ImageView image;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        setContentView(R.layout.main);
        status = (TextView) findViewById(R.id.status);
        image = (ImageView) findViewById(R.id.image);
        findViewById(R.id.photo).setOnClickListener(this);
        findViewById(R.id.inspect).setOnClickListener(this);
    }

    @Override public void onClick(View button) {
        Intent request = new Intent(Intent.ACTION_GET_CONTENT);
        request.setType("image/*");
        request.addCategory(Intent.CATEGORY_OPENABLE);
        startActivityForResult(request, button.getId() == R.id.photo ? 1 : 2);
    }

    @Override protected void onActivityResult(int code, int result, Intent data) {
        if (result != RESULT_OK) {
            status.setText(R.string.cancel);
            image.setImageBitmap(null);
            return;
        }
        Uri selected = data.getData();
        if (code == 1) {
            image.setImageURI(selected);
            status.setText(R.string.chosen);
            return;
        }
        try {
            InputStream stream = getContentResolver().openInputStream(selected);
            Bitmap photo = BitmapFactory.decodeStream(stream);
            stream.close();
            image.setImageBitmap(photo);
            if (photo == null) {
                status.setText(R.string.failed);
            } else {
                int red = (photo.getPixel(0, 0) >> 16) & 255;
                status.setText(getString(R.string.size, photo.getWidth(), photo.getHeight(), red));
            }
        } catch (IOException error) {
            return;
        }
    }
}
