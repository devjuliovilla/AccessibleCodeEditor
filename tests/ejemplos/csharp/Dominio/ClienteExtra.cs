namespace Tienda.Dominio;

public partial class Cliente
{
    public bool Activo { get; set; }

    public decimal Gastado()
    {
        return Pedidos.Where(p => p.Estado == Estado.Pagado).Sum(p => p.Total());
    }
}
