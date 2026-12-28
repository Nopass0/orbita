package dev.orbita.album;

import android.app.Activity;
import android.content.Intent;
import android.graphics.Bitmap;
import android.net.Uri;
import android.os.Bundle;
import android.provider.MediaStore;
import android.view.View;
import android.widget.ImageView;
import android.widget.TextView;

/** Each button uses the Android chooser, with no direct file or network access. */
public final class AlbumActivity extends Activity implements View.OnClickListener {
    private TextView status;
    private ImageView image;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        setContentView(R.layout.main);
        status = (TextView) findViewById(R.id.status);
        image = (ImageView) findViewById(R.id.image);
        findViewById(R.id.photo).setOnClickListener(this);
        findViewById(R.id.shutter).setOnClickListener(this);
        findViewById(R.id.info).setOnClickListener(this);
    }

    @Override public void onClick(View button) {
        if (button.getId() == R.id.photo) {
            Intent pick = new Intent(Intent.ACTION_GET_CONTENT);
            pick.setType("image/*");
            pick.addCategory(Intent.CATEGORY_OPENABLE);
            startActivityForResult(Intent.createChooser(pick, getString(R.string.photo)), 41);
        } else if (button.getId() == R.id.shutter) {
            Intent take = new Intent(MediaStore.ACTION_IMAGE_CAPTURE);
            startActivityForResult(Intent.createChooser(take, null), 42);
        } else if (button.getId() == R.id.info) {
            Intent link = new Intent(Intent.ACTION_VIEW, Uri.parse("https://example.org/"));
            startActivity(Intent.createChooser(link, getString(R.string.info)));
        }
    }

    @Override protected void onActivityResult(int code, int result, Intent data) {
        if (result != RESULT_OK) {
            image.setImageBitmap(null);
            status.setText(R.string.cancel);
        } else if (code == 41) {
            image.setImageURI(data.getData());
            status.setText(R.string.chosen);
        } else if (code == 42) {
            Bitmap photo = (Bitmap) data.getExtras().get("data");
            image.setImageBitmap(photo);
            status.setText(getString(R.string.size, photo.getWidth(), photo.getHeight()));
        }
    }
}
