"""Rilegge i codici QR del programma con un decodificatore indipendente (OpenCV).

Uso:
    cargo test -p openfatt-pdf esporta_matrici -- --ignored
    python tools/verifica-qr.py                      # matrici di target/qr-samples
    python tools/verifica-qr.py pagina.png [...]     # codici in immagini (pagine PDF, catture)

Serve solo a chi sviluppa: richiede Python con opencv-python e numpy.
"""

import pathlib
import sys

import cv2
import numpy as np


def decode(image):
    text, points, _ = cv2.QRCodeDetector().detectAndDecode(image)
    return text if points is not None else ""


def matrix(path):
    rows, text = path.read_text(encoding="utf-8").split("\n===\n", 1)
    cells = np.array([[c == "1" for c in row] for row in rows.split("\n")])
    # zona di rispetto di 4 moduli, 8 pixel per modulo
    cells = np.pad(cells, 4)
    return np.where(np.kron(cells, np.ones((8, 8), bool)), 0, 255).astype(np.uint8), text


def main():
    if len(sys.argv) > 1:
        bad = 0
        for name in sys.argv[1:]:
            image = cv2.imdecode(np.fromfile(name, np.uint8), cv2.IMREAD_GRAYSCALE)
            text = decode(image)
            bad += not text
            print(f"--- {name}\n{text or 'NESSUN CODICE LETTO'}")
        return bad
    folder = pathlib.Path(__file__).parent.parent / "target" / "qr-samples"
    files = sorted(folder.glob("v*.txt"))
    if not files:
        print("Nessuna matrice: eseguire prima il test che le scrive")
        return 1
    bad = 0
    for f in files:
        image, expected = matrix(f)
        ok = decode(image) == expected
        bad += not ok
        print(f"{f.stem}: {len(expected.encode())} byte, {'letto uguale' if ok else 'ERRATO'}")
    return bad


if __name__ == "__main__":
    sys.exit(main())
