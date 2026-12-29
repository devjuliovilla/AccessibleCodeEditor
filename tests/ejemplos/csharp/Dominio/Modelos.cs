namespace Tienda.Dominio;

public interface IEntidad
{
    int Id { get; }
    string Nombre { get; }
}

public abstract class Entidad : IEntidad
{
    public int Id { get; init; }
    public string Nombre { get; set; } = "";
    public virtual string Describir() => $"{Id} {Nombre}";
}

public class Direccion
{
    public string Calle { get; set; } = "";
    public Ciudad Ciudad { get; set; } = new();
}

public class Ciudad
{
    public string Nombre { get; set; } = "";
}

public partial class Cliente : Entidad
{
    public Direccion Direccion { get; set; } = new();
    public List<Pedido> Pedidos { get; } = [];
    public override string Describir() => "Cliente " + base.Describir();
}

public class Producto : Entidad
{
    public decimal Precio { get; set; }
}

public class Pedido : Entidad
{
    public required Cliente Cliente { get; init; }
    public List<Linea> Lineas { get; } = [];
    public Estado Estado { get; set; }
    public decimal Total() => Lineas.Sum(l => l.Producto.Precio * l.Cantidad);
}

public record Linea(Producto Producto, int Cantidad);

public enum Estado { Nuevo, Pagado }
