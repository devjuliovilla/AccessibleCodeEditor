<# Contrae aquí: 2 líneas
   Un comentario de varias líneas.
#>
function Get-Saludo { # Contrae aquí: 7 líneas
    param([string]$Nombre)
    if ($Nombre) { # Contrae aquí: 1 línea
        "Hola, $Nombre"
    } else {
        "Hola }"
    }
}
