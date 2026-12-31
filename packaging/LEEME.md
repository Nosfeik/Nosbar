# Armar un paquete

No hay releases ni paquetes publicados, y no los va a haber. Esto es para armar uno en tu máquina desde el clon, por ejemplo para instalar nosbar en otra sin compilar ahí.

```
armar                nosbar-VERSION-x86_64.tar.gz: binario, extensión ya compilada, sesión, fuentes e `install`
recetas              el control del .deb y el .spec, con las dependencias de instalador/requisitos
en-contenedor        el .deb o el .rpm, cada uno en su distribución
probar               instala y quita el .tar.gz y los paquetes en contenedores
```

```bash
packaging/armar                                                # deja el .tar.gz en packaging/salida
packaging/recetas packaging/salida/nosbar-*.tar.gz
packaging/en-contenedor deb packaging/salida/nosbar-*.tar.gz packaging/salida
```

El binario pide la glibc de donde se compiló, así que abre en esa distribución y en las más nuevas.

`install` es la entrada del `.tar.gz` y también `nosbar-setup`. `al-sistema` es dónde queda cada cosa en un paquete de distribución; los dos lo usan. Qué se necesita y cómo se llama en cada distribución está nada más en [`instalador/requisitos`](../instalador/requisitos).

La versión está en un solo lugar, `version` de `shell/Cargo.toml`. Lo que se arma lleva también el commit (`0.1.0+r14.0123abc`), y `nosbar --version` dice las dos cosas.
