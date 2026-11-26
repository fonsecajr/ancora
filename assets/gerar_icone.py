"""Gera assets/ancora.ico (e uma prévia PNG) — a âncora branca num fundo azul.
Uso: python assets/gerar_icone.py   (requer Pillow)"""
from PIL import Image, ImageDraw

S = 1024
AZUL = (24, 104, 214, 255)
BRANCO = (255, 255, 255, 255)


def desenhar():
    im = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    d.rounded_rectangle([32, 32, S - 32, S - 32], radius=210, fill=AZUL)
    cx, t = S // 2, 84  # centro e espessura do traço
    # argola
    d.ellipse([cx - 104, 150, cx + 104, 358], outline=BRANCO, width=t - 16)
    # haste
    d.rounded_rectangle([cx - t // 2, 340, cx + t // 2, 800], radius=t // 2, fill=BRANCO)
    # cepo (barra horizontal)
    d.rounded_rectangle([cx - 190, 420, cx + 190, 420 + t - 8], radius=(t - 8) // 2, fill=BRANCO)
    # braços: meia-lua inferior
    d.arc([cx - 300, 330, cx + 300, 850], start=20, end=160, fill=BRANCO, width=t)
    # unhas (pontas em seta)
    for sx in (-1, 1):
        px = cx + sx * 290
        d.polygon([(px - sx * 120, 640), (px + sx * 70, 520), (px + sx * 80, 720)], fill=BRANCO)
    return im


im = desenhar()
im.resize((256, 256), Image.LANCZOS).save("assets/ancora-previa.png")
im.save("assets/ancora.ico", sizes=[(16, 16), (20, 20), (24, 24), (32, 32), (40, 40), (48, 48), (64, 64), (256, 256)])
# prévia dos tamanhos pequenos, ampliados, para conferir a leitura na bandeja
tira = Image.new("RGBA", (16 * 8 + 24 * 8 + 32 * 8 + 40, 32 * 8 + 20), (40, 40, 40, 255))
x = 10
for n in (16, 24, 32):
    tira.paste(im.resize((n, n), Image.LANCZOS).resize((n * 8, n * 8), Image.NEAREST), (x, 10))
    x += n * 8 + 10
tira.save("assets/ancora-previa-pequenos.png")
print("ok")
