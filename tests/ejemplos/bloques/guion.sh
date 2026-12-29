#!/bin/bash
saludar() { # Contrae aquí: 2 líneas
  echo "Hola, $1 }"
}

if [ "$1" = "todos" ]; then # Contrae aquí: 4 líneas
  for nombre in Marta Diego; do # Contrae aquí: 2 líneas
    saludar "$nombre"
  done
fi

case "$1" in # Contrae aquí: 3 líneas
  uno) echo 1 ;;
  dos) echo 2 ;;
esac
