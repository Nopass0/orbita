package actions;

import android.content.Intent;
import android.view.View;
import dev.orbita.byline.ReaderFragment;

/** The receiver comes exclusively from the constructor's final field. */
public final class Open implements View.OnClickListener {
    public final ReaderFragment host;

    public Open(ReaderFragment host) {
        this.host = host;
    }

    @Override public void onClick(View button) {
        ReaderFragment page = host;
        page.getClass();
        Intent request = new Intent("android.intent.action.OPEN_DOCUMENT");
        request.addCategory(Intent.CATEGORY_OPENABLE);
        request.setType("text/*");
        page.startActivityForResult(request, 1);
    }
}
