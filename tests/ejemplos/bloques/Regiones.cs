namespace Ejemplos;

/* Contrae aquí: 2 líneas
 * Un comentario de varias líneas.
 */
public class Regiones
{
    #region Contrae aquí: 7 líneas
    public int Sumar(int a, int b)
    { // Contrae aquí: 4 líneas
        var total = a + b;
        return total;
    }

    #endregion

    public int[] Numeros() =>
    [ // Contrae aquí: 4 líneas
        1,
        2,
    ];
}
