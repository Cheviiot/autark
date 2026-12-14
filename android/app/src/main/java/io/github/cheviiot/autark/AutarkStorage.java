package io.github.cheviiot.autark;

import android.app.Activity;
import android.content.ContentResolver;
import android.database.Cursor;
import android.net.Uri;
import android.provider.DocumentsContract;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;

/**
 * Minimal Storage Access Framework bridge using only framework APIs (no
 * AndroidX DocumentFile).  Rust passes document/tree URIs and receives JSON or
 * status strings; all file operations stay inside the granted tree.
 */
public final class AutarkStorage {
    private AutarkStorage() {}

    private static String error(Exception e) {
        return "ERR:" + e.getClass().getSimpleName() + ": " + e.getMessage();
    }

    public static String list(Activity activity, String rootTreeUri, String docUri) {
        try {
            Uri tree = Uri.parse(rootTreeUri);
            Uri doc = Uri.parse(docUri);
            String docId;
            if (DocumentsContract.isDocumentUri(activity, doc) && !doc.equals(tree)) {
                docId = DocumentsContract.getDocumentId(doc);
            } else {
                docId = DocumentsContract.getTreeDocumentId(tree);
            }
            Uri children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, docId);
            ContentResolver resolver = activity.getContentResolver();
            JSONArray out = new JSONArray();
            String[] projection = new String[] {
                    DocumentsContract.Document.COLUMN_DOCUMENT_ID,
                    DocumentsContract.Document.COLUMN_DISPLAY_NAME,
                    DocumentsContract.Document.COLUMN_MIME_TYPE,
                    DocumentsContract.Document.COLUMN_SIZE,
            };
            try (Cursor cursor = resolver.query(children, projection, null, null, null)) {
                if (cursor == null) {
                    return "ERR:query returned no cursor";
                }
                while (cursor.moveToNext()) {
                    String id = cursor.getString(0);
                    String name = cursor.getString(1);
                    String mime = cursor.getString(2);
                    long size = cursor.isNull(3) ? 0 : cursor.getLong(3);
                    if (id == null || name == null) continue;
                    JSONObject item = new JSONObject();
                    item.put("name", name);
                    item.put("is_dir", DocumentsContract.Document.MIME_TYPE_DIR.equals(mime));
                    item.put("size", Math.max(0, size));
                    item.put("uri", DocumentsContract.buildDocumentUriUsingTree(tree, id).toString());
                    out.put(item);
                }
            }
            return out.toString();
        } catch (Exception e) {
            return error(e);
        }
    }

    public static String importToLocal(Activity activity, String docUri, String destPath) {
        try {
            Uri uri = Uri.parse(docUri);
            File dest = new File(destPath);
            File parent = dest.getParentFile();
            if (parent != null) parent.mkdirs();
            try (InputStream in = activity.getContentResolver().openInputStream(uri);
                 OutputStream out = new FileOutputStream(dest)) {
                if (in == null) return "ERR:cannot open document";
                byte[] buf = new byte[65536];
                int n;
                while ((n = in.read(buf)) > 0) out.write(buf, 0, n);
            }
            return "OK:" + destPath;
        } catch (Exception e) {
            return error(e);
        }
    }

    public static String exportFromLocal(Activity activity, String parentDocUri, String name, String srcPath, String mime) {
        try {
            ContentResolver resolver = activity.getContentResolver();
            Uri parent = Uri.parse(parentDocUri);
            Uri created = DocumentsContract.createDocument(resolver, parent, mime == null || mime.isEmpty() ? "application/octet-stream" : mime, name);
            if (created == null) return "ERR:createDocument failed";
            try (InputStream in = new java.io.FileInputStream(srcPath);
                 OutputStream out = resolver.openOutputStream(created, "wt")) {
                if (out == null) return "ERR:cannot open output stream";
                byte[] buf = new byte[65536];
                int n;
                while ((n = in.read(buf)) > 0) out.write(buf, 0, n);
            }
            return "OK:" + created.toString();
        } catch (Exception e) {
            return error(e);
        }
    }

    public static String mkdir(Activity activity, String parentDocUri, String name) {
        try {
            ContentResolver resolver = activity.getContentResolver();
            Uri created = DocumentsContract.createDocument(resolver, Uri.parse(parentDocUri), DocumentsContract.Document.MIME_TYPE_DIR, name);
            if (created == null) return "ERR:createDocument failed";
            return "OK:" + created.toString();
        } catch (Exception e) {
            return error(e);
        }
    }

    public static String rename(Activity activity, String docUri, String newName) {
        try {
            Uri renamed = DocumentsContract.renameDocument(activity.getContentResolver(), Uri.parse(docUri), newName);
            if (renamed == null) return "ERR:renameDocument failed";
            return "OK:" + renamed.toString();
        } catch (Exception e) {
            return error(e);
        }
    }

    public static String delete(Activity activity, String docUri) {
        try {
            boolean ok = DocumentsContract.deleteDocument(activity.getContentResolver(), Uri.parse(docUri));
            return ok ? "OK" : "ERR:deleteDocument failed";
        } catch (Exception e) {
            return error(e);
        }
    }
}
