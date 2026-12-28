using System;

namespace Demo;

// Comentario con acentos: ñandú, acción, 😀, 漢字.
public class Saludo
{
    private readonly string _nombre = "Ana \"la jefa\"";

    /* Comentario
       de varias líneas */
    public int Sumar(int a, int b) => a + b * 2;

	public bool EsValido(int? x)
	{
		return x is not null && x >= 0 || _nombre != "";  
	}
}
